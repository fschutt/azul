use super::*;
use crate::sqlgate::normalize::Dialect;
use crate::{
    package::phpscan::{lex, sites},
    sqlgate::allowlist::Allowlist,
};

const KEY: &[u8] = b"the statement key of a test site";

fn planned(files: &[(&str, &str)]) -> (Planner, Vec<String>) {
    planned_for(BackendKind::MySql, files)
}

fn planned_for(engine: BackendKind, files: &[(&str, &str)]) -> (Planner, Vec<String>) {
    let mut planner = Planner::new(KEY, "main", engine);
    for (path, text) in files {
        let lexed = lex(text.as_bytes(), true);
        let found = sites(text.as_bytes(), &lexed);
        planner.add_file(path, &lexed.tokens, &found);
    }
    let rewritten = files.iter().map(|(path, text)| String::from_utf8(planner.rewrite(path, text.as_bytes()).unwrap_or_else(|| text.as_bytes().to_vec())).unwrap()).collect();
    (planner, rewritten)
}

#[test]
fn a_literal_site_becomes_a_call_and_the_entry_holds_the_template() {
    let (planner, out) = planned(&[("php/User.php", "<?php\n$r = $this->db->query('SELECT * FROM users WHERE email = ?', array($email));\n")]);
    assert_eq!(planner.entries.len(), 1);
    let entry = &planner.entries[0];
    assert_eq!(entry.template, "SELECT * FROM users WHERE email = ?");
    assert_eq!(entry.name, "User_2");
    assert_eq!(entry.origin, "rewrite php/User.php:2");
    assert_eq!(out[0], format!("<?php\n$r = $this->db->query('CALL az_{}(?)', array($email));\n", entry.handle));
    assert_eq!(planner.places, [vec!["php/User.php:2".to_string()]]);
}

#[test]
fn the_rewritten_call_passes_the_gate_with_emulated_and_real_prepares() {
    let (planner, out) = planned(&[("a.php", "<?php\n$x = $db->query(\"SELECT string_id, string FROM translation_de WHERE page_id = 'GLOBAL' AND n > ?\", [$n]);\n")]);
    let mut list = Allowlist::new(false, 0);
    for entry in &planner.entries {
        list.insert(entry.clone()).unwrap();
    }
    let handle = &planner.entries[0].handle;
    assert!(out[0].contains(&format!("'CALL az_{handle}(?)'")), "{}", out[0]);
    let claims = |_: &str| -> Option<Value> { None };
    let real = list.check_text(&format!("CALL az_{handle}(?)"), Dialect::default(), Limits::default(), &claims).unwrap();
    assert_eq!(real.args.len(), 2, "the fixed value and the client's");
    assert!(list.check_text(&format!("CALL az_{handle}(5)"), Dialect::default(), Limits::default(), &claims).is_ok());
}

#[test]
fn two_sites_with_different_written_values_share_one_statement() {
    let (planner, out) = planned(&[
        ("a.php", "<?php\n$x = $db->query(\"SELECT s FROM t WHERE page = 'GLOBAL' AND lang = 'de'\");\n"),
        ("b.php", "<?php\n$y = $db->query(\"SELECT s FROM t WHERE page = 'ADMIN' AND lang = 'de'\");\n"),
    ]);
    assert_eq!(planner.entries.len(), 1);
    let entry = &planner.entries[0];
    assert_eq!(entry.rules, [Rule::Client, Rule::Fixed(Value::Bytes(b"de".to_vec()))]);
    assert_eq!(planner.places[0], ["a.php:2", "b.php:2"]);
    assert!(out[0].contains(&format!("'CALL az_{}(\\'GLOBAL\\')'", entry.handle)), "{}", out[0]);
    assert!(out[1].contains(&format!("'CALL az_{}(\\'ADMIN\\')'", entry.handle)), "{}", out[1]);
}

#[test]
fn named_marks_keep_their_names_in_the_call() {
    assert_eq!(named_to_marks("SELECT a::int FROM t WHERE x = :x AND y = ':no' AND z = :z_2"), ("SELECT a::int FROM t WHERE x = ? AND y = ':no' AND z = ?".to_string(), vec!["x".to_string(), "z_2".to_string()]));
    let (planner, out) = planned(&[("a.php", "<?php\n$s = $pdo->prepare('UPDATE users SET name = :name WHERE id = :id');\n")]);
    assert_eq!(planner.entries[0].template, "UPDATE users SET name = ? WHERE id = ?");
    assert_eq!(planner.entries[0].kind, Kind::Write);
    assert!(out[0].contains(&format!("'CALL az_{}(:name, :id)'", planner.entries[0].handle)));
}

#[test]
fn sites_that_cannot_be_taken_are_notes_and_stay_as_they_are() {
    let text = "<?php\n$db->query('DROP TABLE users');\n$db->query('SELECT 1; SELECT 2');\n$db->query('SELECT * FROM t WHERE id IN (1, 2)');\n$db->query('SELECT * FROM t WHERE a = ? AND b = :b');\n";
    let (planner, out) = planned(&[("a.php", text)]);
    let codes: Vec<(&str, &str)> = planner.notes.iter().map(|note| (note.place.as_str(), note.code)).collect();
    assert_eq!(codes, [("a.php:2", "pkg-sql-ddl"), ("a.php:3", "AZ_DENIED_MULTI"), ("a.php:4", "pkg-sql-list"), ("a.php:5", "pkg-sql-marks")]);
    assert!(planner.entries.is_empty());
    assert_eq!(out[0], text);
}

#[test]
fn a_variable_given_one_string_is_rewritten_where_it_is_given() {
    let text = "<?php\nfunction f($h) {\n  $sql = \"SELECT id FROM maps WHERE hash = ?\";\n  $a = $this->db->query($sql, array($h));\n  $b = $this->db->query($sql, array($h));\n}\n";
    let (planner, out) = planned(&[("Map.php", text)]);
    assert_eq!(planner.entries.len(), 1);
    assert_eq!(planner.places[0].len(), 2);
    assert_eq!(out[0], text.replace("\"SELECT id FROM maps WHERE hash = ?\"", &format!("'CALL az_{}(?)'", planner.entries[0].handle)));
}

/// Review of 5b4944d2ad, rows 10 and 13.
#[test]
fn the_plan_holds_only_what_the_relay_takes_and_reads_sql_as_its_database_does() {
    let text = "<?php\n$db->exec('START TRANSACTION');\n$db->exec('INSERT INTO a (b) VALUES (LAST_INSERT_ID())');\n$db->query('SELECT a FROM t');\n";
    let (planner, out) = planned(&[("a.php", text)]);
    assert_eq!(planner.notes.iter().map(|note| note.code).collect::<Vec<_>>(), ["pkg-sql-never", "pkg-sql-never"]);
    assert_eq!(planner.entries.len(), 1);
    assert!(out[0].contains("'START TRANSACTION'"));
    let (manifest, texts) = planner.halves();
    assert!(crate::relay::store::parse_entries(&manifest, &texts, Some(BackendKind::MySql)).is_ok());

    let (planner, _) = planned_for(BackendKind::LibSql, &[("a.php", "<?php\n$db->query('SELECT \"id\" FROM \"t\" --all of them\nWHERE a = ?');\n")]);
    assert_eq!(planner.entries[0].template, "SELECT \"id\" FROM \"t\" WHERE a = ?");
    let (manifest, texts) = planner.halves();
    assert!(crate::relay::store::parse_entries(&manifest, &texts, Some(BackendKind::LibSql)).is_ok());
    assert!(crate::relay::store::parse_entries(&manifest, &texts, Some(BackendKind::MySql)).unwrap_err().contains("--engine mysql"));
}
