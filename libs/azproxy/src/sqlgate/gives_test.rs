use super::*;
use crate::sqlgate::normalize::{normalize, Limits};

fn read(rules: &str, sql: &str) -> Result<Gives, String> {
    Gives::read(rules, &normalize(sql, Dialect::default(), Limits::default()).unwrap().template, Dialect::default())
}

static POSTS: &str = r#"{ "tables": [{ "name": "posts", "columns": ["id", "title"], "blank": ["body"], "rows": "state = 'live'" }], "rows": "one" }"#;
static SETTINGS: &str = r#"{ "tables": [{ "name": "settings", "columns": ["name", "value", "early"],
  "named": { "name": "name", "value": "value", "give": { "title": true, "look": { "give": ["color"], "unused": ["old"] } }, "unused": ["jobs"], "asks_again": true } }] }"#;

#[test]
fn a_table_is_replaced_by_what_everybody_may_read_wherever_it_stands() {
    let shown = "(SELECT `id`, `title`, '' AS `body` FROM posts WHERE (state = 'live'))";
    for (sql, runs) in [
        ("SELECT * FROM posts WHERE id = ?", format!("SELECT * FROM {shown} AS posts WHERE id = ?")),
        ("SELECT p.id FROM posts AS p WHERE p.id = ?", format!("SELECT p.id FROM {shown} AS p WHERE p.id = ?")),
        ("SELECT p.id FROM posts p, posts WHERE p.id = ?", format!("SELECT p.id FROM {shown} p, {shown} AS posts WHERE p.id = ?")),
        ("SELECT id FROM posts WHERE id IN (SELECT id FROM posts) LIMIT ?", format!("SELECT id FROM {shown} AS posts WHERE id IN (SELECT id FROM {shown} AS posts) LIMIT ?")),
        ("SELECT id FROM posts LEFT JOIN posts AS b ON b.id = posts.id", format!("SELECT id FROM {shown} AS posts LEFT JOIN {shown} AS b ON b.id = posts.id")),
    ] {
        assert_eq!(read(POSTS, sql).unwrap().sql(), runs, "{sql}");
    }
    let raw = read(&POSTS.replace("posts", "Posts"), "SELECT id FROM `Posts` ORDER BY id").unwrap();
    assert!(raw.sql().contains("FROM `Posts` WHERE") && raw.sql().ends_with(") AS `Posts` ORDER BY id"), "{}", raw.sql());
}

#[test]
fn a_value_that_a_page_may_need_has_a_mark_in_its_place() {
    let rules = POSTS.replace(r#""blank": ["body"]"#, r#""marked": ["body"]"#);
    assert!(read(&rules, "SELECT * FROM posts WHERE id = ?").unwrap().sql().contains("(SELECT `id`, `title`, 'azlheld0' AS `body` FROM posts"));
    let twice = rules.replace(r#"["id", "title"]"#, r#"["id", "title", "body"]"#);
    assert!(twice != rules && read(&twice, "SELECT * FROM posts WHERE id = ?").is_err(), "given and marked");
    // host.js looks for this word and its hashes.
    let host = include_str!("../../../php-client/web/host.js");
    for word in [HELD.to_string(), azlin_sdt::text::hex(&azul_crypto::hash::sha256_parts(&[HELD.as_bytes()]))] {
        assert!(host.contains(&format!("\"{word}\"")), "{word}");
    }
}

#[test]
fn what_could_read_more_is_no_entry() {
    for sql in [
        "SELECT * FROM users",
        "SELECT * FROM posts JOIN users ON users.id = posts.id",
        "SELECT * FROM posts WHERE id IN (SELECT id FROM users)",
        "SELECT * FROM posts WHERE id IN (TABLE users)",
        "SELECT * FROM shop.posts",
        "SELECT * FROM posts UNION SELECT * FROM users",
        "WITH a AS (SELECT * FROM posts) SELECT * FROM posts",
        "SELECT 1",
        "SELECT * FROM POSTS",
        "SHOW TABLES",
        "DELETE FROM posts",
    ] {
        assert!(read(POSTS, sql).is_err(), "{sql}");
    }
    for (rules, why) in [
        (POSTS.replace("\"title\"", "\"password\""), "a password"),
        (POSTS.replace("\"title\"", "\"title` FROM users --\""), "a column that is none"),
        (POSTS.replace("state = 'live'", "1 = 1) OR (1 = 1"), "two expressions"),
        (POSTS.replace("state = 'live'", "state = 'live"), "an open quote"),
        (POSTS.replace("state = 'live'", "id = ?"), "a value of the visitor"),
        (POSTS.replace("state = 'live'", "1 = 1 -- "), "a comment"),
        (POSTS.replace("\"blank\"", "\"empty\""), "a word that nobody knows"),
        (POSTS.replace("\"one\"", "\"each\""), "one row for each value of no list"),
        ("{}".to_string(), "no tables"),
    ] {
        assert!(read(&rules, "SELECT * FROM posts WHERE id = ?").is_err(), "{why}");
    }
}

#[test]
fn a_held_row_is_found_by_what_is_known_of_it_alone() {
    let rules = POSTS.replace("\"rows\": \"state = 'live'\"", "\"rows\": \"state = 'live'\", \"held\": \"state = 'locked'\", \"known\": [\"id\"]");
    let gives = read(&rules, "SELECT * FROM posts WHERE id = ?").unwrap();
    assert_eq!(gives.held(), ["SELECT * FROM (SELECT `id`, '' AS `title`, '' AS `body` FROM posts WHERE (state = 'locked')) AS posts WHERE id = ?"]);
    let no = read(&rules, "SELECT id FROM posts WHERE title LIKE ?").unwrap_err();
    assert!(no.contains("title of posts"), "a visitor would learn the title of a locked page letter by letter: {no}");
    assert_eq!(gives.without(vec!["a".into()]), Answer::OnServer);
}

#[test]
fn a_table_of_settings_is_read_as_it_is_or_not_at_all() {
    for sql in ["SELECT name, value FROM settings WHERE early IN ('yes')", "SELECT * FROM settings", "SELECT s.name, s.value FROM settings AS s"] {
        let gives = read(SETTINGS, sql).unwrap();
        assert_eq!(gives.columns_of_a_row(), Some(("value", Some("name"))), "{sql}");
        assert_eq!(gives.without(vec!["mail".into()]), Answer::Goes { held: vec!["mail".into()] });
    }
    let one = read(SETTINGS, "SELECT value FROM settings WHERE name = 'title' LIMIT 1").unwrap();
    assert_eq!(one.columns_of_a_row(), Some(("value", None)));
    assert_eq!(one.without(vec!["title".into()]), Answer::OnServer, "it was asked for");
    let known = "CAST(`name` AS BINARY) IN (X'6C6F6F6B', X'7469746C65')";
    assert!(one.sql().contains(&format!("FROM settings WHERE 1 = 1 AND {known})")), "{}", one.sql());
    assert!(one.held()[0].contains("SELECT `name`, '' AS `value`, `early` FROM settings"), "the value stays in the database: {}", one.held()[0]);

    for sql in [
        "SELECT value FROM settings",
        "SELECT value FROM settings WHERE name <> ?",
        "SELECT value FROM settings WHERE name = ? OR early = ?",
        "SELECT value FROM settings WHERE early = ?",
        "SELECT value AS name, name AS value FROM settings",
        "SELECT value name, name value FROM settings",
        "SELECT name, value, value FROM settings",
        "SELECT name, value FROM settings WHERE value LIKE ?",
        "SELECT name, value FROM settings ORDER BY value",
        "SELECT name, UPPER(value) FROM settings",
        "SELECT name FROM settings WHERE value = ?",
        "SELECT COUNT(*) FROM settings",
        "SELECT a.name, a.value FROM settings AS a JOIN settings AS b ON a.name = b.name",
        "SELECT name, value FROM settings UNION SELECT name, value FROM settings",
    ] {
        assert!(read(SETTINGS, sql).is_err(), "{sql}");
    }
}

#[test]
fn of_a_value_that_is_a_list_only_the_named_entries_go_out() {
    let gives = read(SETTINGS, "SELECT name, value FROM settings").unwrap();
    let part = |value: &str| gives.part_of("look", value.as_bytes()).map(|part| String::from_utf8(part).unwrap());
    assert_eq!(part(r#"a:2:{s:5:"color";s:3:"red";s:3:"old";a:1:{i:0;s:2:"x}";}}"#).as_deref(), Some(r#"a:1:{s:5:"color";s:3:"red";}"#));
    assert_eq!(part(r#"a:1:{s:5:"color";O:1:"C":1:{s:1:"a";d:0.5;}}"#).as_deref(), Some(r#"a:1:{s:5:"color";O:1:"C":1:{s:1:"a";d:0.5;}}"#));
    for value in [
        r#"a:2:{s:5:"color";s:3:"red";s:3:"key";s:7:"planted";}"#,
        r#"a:1:{s:5:"color";R:1;}"#,
        r#"a:1:{s:5:"color";s:9:"red";}"#,
        r#"a:1:{s:5:"color";s:3:"red";}s:7:"planted";"#,
        r#"a:9:{s:5:"color";s:3:"red";}"#,
        "a:1:{s:5:\"color\";s:99999999999999999999:\"red\";}",
        "planted",
        "",
    ] {
        assert_eq!(part(value), None, "{value}");
    }
    let deep = format!("a:1:{{s:5:\"color\";{}{}}}", "a:1:{i:0;".repeat(5000), "}".repeat(5000));
    assert_eq!(part(&deep), None, "a value that is deeper than any page needs");
    assert_eq!(gives.part_of("title", b"My site"), Some(b"My site".to_vec()));
    assert_eq!(gives.part_of("mail", b"planted"), None);
}

#[test]
fn a_list_gets_its_marks_and_a_count_of_rows_is_told_apart() {
    let template = "SELECT id FROM posts WHERE id IN (?+) AND a = ? AND b IN (?+) LIMIT ?, ?";
    assert_eq!(lists(template), [true, false, true, false, false]);
    assert_eq!(with_marks(template, &[3, 1, 1, 1, 1]), "SELECT id FROM posts WHERE id IN (?, ?, ?) AND a = ? AND b IN (?) LIMIT ?, ?");
    assert_eq!(counts(template), [None, None, None, Some(Count::Skip), Some(Count::Most)]);
    assert_eq!(counts("SELECT a FROM b WHERE c = ? LIMIT ? OFFSET ?"), [None, Some(Count::Most), Some(Count::Skip)]);
}
