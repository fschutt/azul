use std::cell::RefCell;

use super::*;
use crate::{relay::backend::Column, sqlgate::normalize::{normalize, Dialect, Limits}};

static SETTINGS: &str = r#"{ "tables": [{ "name": "settings", "columns": ["name", "value"],
  "named": { "name": "name", "value": "value", "give": { "title": true, "look": { "give": ["color"] } }, "asks_again": true } }] }"#;

fn text(value: &str) -> BindValue {
    BindValue::Text(value.to_string())
}

fn table(columns: &[&str], rows: &[&[&str]]) -> QueryResult {
    QueryResult {
        columns: columns.iter().map(|name| Column { name: (*name).to_string(), org_name: String::new(), sql_type: "TEXT".to_string() }).collect(),
        rows: rows.iter().map(|row| row.iter().map(|cell| text(cell)).collect()).collect(),
        ..QueryResult::empty_ok(0, None)
    }
}

/// Runs `sql` against a database that gives `rows`, and `held` when it is asked what is held back; and what it was asked.
fn run(rules: &str, sql: &str, sizes: &[usize], args: &[BindValue], rows: &QueryResult, held: &QueryResult) -> (Result<QueryResult, RelayError>, Vec<Vec<BindValue>>) {
    let template = normalize(sql, Dialect::default(), Limits::default()).unwrap().template;
    let gives = Arc::new(Gives::read(rules, &template, Dialect::default()).unwrap());
    let asked = RefCell::new(Vec::new());
    let main = with_marks(gives.sql(), sizes);
    let given = Given::new(gives, &template, sizes);
    let result = given.answer(&main, args, 100, &|sql, args| {
        asked.borrow_mut().push(args.to_vec());
        Ok(if sql == main { rows.clone() } else { held.clone() })
    });
    (result, asked.into_inner())
}

#[test]
fn a_held_setting_is_named_and_one_that_is_asked_for_sends_the_page_to_the_server() {
    let rows = table(&["name", "value"], &[&["title", "My site"], &["look", r#"a:2:{s:5:"color";s:3:"red";s:3:"key";s:7:"planted";}"#]]);
    let held = table(&["name", "value"], &[&["mail", ""]]);
    let (all, _) = run(SETTINGS, "SELECT name, value FROM settings", &[], &[], &rows, &held);
    let all = all.unwrap();
    assert_eq!((all.rows.len(), all.held.clone()), (1, vec!["look".to_string(), "mail".to_string()]), "a list with an entry that nobody knows is held back whole");
    assert!(!all.to_json(false).to_string().contains("planted"));

    let one = "SELECT value FROM settings WHERE name = ? LIMIT 1";
    let nothing = table(&["value"], &[]);
    let answer = |name: &str, rows: &QueryResult, held: &QueryResult| run(SETTINGS, one, &[1, 1], &[text(name), BindValue::Int(1)], rows, held).0;
    assert_eq!(answer("title", &table(&["value"], &[&["My site"]]), &nothing).unwrap().rows, vec![vec![text("My site")]]);
    assert!(answer("nowhere", &nothing, &nothing).unwrap().rows.is_empty(), "a setting that does not exist");
    assert!(matches!(answer("mail", &nothing, &table(&["value"], &[&[""]])), Err(RelayError::Denied { code: ON_SERVER, .. })));
    assert!(answer("TITLE", &table(&["value"], &[&["x"]]), &nothing).is_err(), "a name that the database takes for another one");

    let (whole, _) = run(&SETTINGS.replace("true }", "false }"), "SELECT name, value FROM settings", &[], &[], &rows, &held);
    assert!(whole.is_err(), "an app that never asks again gets nothing");
}

#[test]
fn a_page_that_misses_a_row_or_has_a_held_one_is_made_by_the_server_and_nobody_learns_why() {
    let rules = |rows: &str| format!(r#"{{ "tables": [{{ "name": "posts", "columns": ["id", "title"], "rows": "state = 'live'", "held": "state = 'locked'", "known": ["id"] }}], "rows": "{rows}" }}"#);
    let sql = "SELECT id, title FROM posts WHERE id IN (?+) LIMIT ?, ?";
    let args = [text("1"), text("2"), text("1"), BindValue::Int(20), BindValue::Int(10)];
    let (none, one, two) = (table(&["id", "title"], &[]), table(&["id", "title"], &[&["1", "a"]]), table(&["id", "title"], &[&["1", "a"], &["2", "b"]]));
    let locked = table(&["id", "title"], &[&["2", ""]]);
    let ask = |rows: &str, found: &QueryResult, held: &QueryResult| run(&rules(rows), sql, &[3, 1, 1], &args, found, held);
    assert!(ask("each", &two, &none).0.is_ok(), "one row for each different value");
    assert!(ask("one", &one, &none).0.is_ok() && ask("any", &none, &none).0.is_ok());
    let refused: Vec<RelayError> = [ask("each", &one, &none), ask("one", &none, &none), ask("any", &one, &locked)].into_iter().map(|(answer, _)| answer.unwrap_err()).collect();
    assert!(refused.windows(2).all(|two| two[0] == two[1]), "{refused:?}");
    let asked = ask("any", &two, &none).1;
    assert_eq!(asked[0], args);
    assert_eq!(asked[1][3..], [BindValue::Int(0), BindValue::Int(100)], "a held row on another page of the list counts");
    let cut = QueryResult { truncated: true, ..two.clone() };
    assert!(ask("any", &cut, &none).0.is_err() && ask("any", &two, &QueryResult { truncated: true, ..none.clone() }).0.is_err(), "an answer that is cut is no answer");
}

#[test]
fn a_page_of_a_list_goes_out_when_the_held_row_is_on_another_page() {
    let rules = r#"{ "tables": [{ "name": "posts", "columns": ["id", "title"], "rows": "state = 'live'", "held": "state = 'locked'", "known": ["id"] }] }"#;
    let template = normalize("SELECT SQL_CALC_FOUND_ROWS id FROM posts ORDER BY id LIMIT ?, ?", Dialect::default(), Limits::default()).unwrap().template;
    let gives = Arc::new(Gives::read(rules, &template, Dialect::default()).unwrap());
    let (live, locked, both) = (gives.sql().to_string(), gives.held()[0].clone(), gives.pages().unwrap().to_string());
    assert!(both.contains("UNION ALL") && both.contains("'' AS `title`"), "of a held row it reads what everybody may know: {both}");
    let given = Given::new(gives, &template, &[1, 1]);
    let args = [BindValue::Int(0), BindValue::Int(2)];
    let page = |rows: &[&[&str]], found: u64| QueryResult { found: Some(found), ..table(&["id"], rows) };
    let answer = |with_held: &QueryResult| {
        given.answer(&live, &args, 100, &|sql, asked| {
            Ok(if sql == live {
                page(&[&["1"], &["2"]], 5)
            } else if sql == locked {
                page(&[&["9"]], 1)
            } else {
                assert!(sql == both && asked == args, "with the count of the visitor");
                with_held.clone()
            })
        })
    };
    let goes = answer(&page(&[&["1"], &["2"]], 6)).unwrap();
    assert_eq!((goes.rows.len(), goes.found), (2, Some(6)), "the server's page counts the held one, too");
    for with_held in [page(&[&["1"], &["9"]], 6), page(&[&["9"], &["1"]], 6), QueryResult { truncated: true, ..page(&[&["1"], &["2"]], 6) }] {
        assert!(matches!(answer(&with_held), Err(RelayError::Denied { code: ON_SERVER, .. })));
    }
}

#[test]
fn a_list_travels_as_one_text() {
    let sent = text_of_list(&[SqlValue::Int(4), SqlValue::Bytes(b"a\"b".to_vec())]).unwrap();
    assert_eq!(sent, text(r#"["4","a\"b"]"#));
    assert_eq!(list_of(&sent).unwrap(), vec![text("4"), text("a\"b")]);
    assert!(text_of_list(&[SqlValue::Bytes(vec![0xFF])]).is_none() && text_of_list(&[SqlValue::Number("1.5".into())]).is_none());
    let long = format!("[{}1]", "1,".repeat(DEFAULT_LIMITS.max_list));
    for wrong in ["[]", "4", "[[1]]", "[null]", "[{\"blob_b64\":\"\"}]", "[1", long.as_str()] {
        assert!(list_of(&text(wrong)).is_err(), "{wrong}");
    }
    assert!(list_of(&BindValue::Int(4)).is_err());
}
