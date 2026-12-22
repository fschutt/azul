use azproxy::sqlgate::allowlist::{handle_of, statement_id};

use super::*;

const TEXT: &str = "SELECT id, COUNT(DISTINCT a, b), `name` FROM orders WHERE id = ?";

fn lists(text: &str) -> (String, String) {
    let id = statement_id(text);
    let handle = handle_of(b"site key", &id).unwrap();
    (
        format!("format = \"azl-statement-manifest\"\nversion = 1\n\n[[stmt]]\nhandle = \"{handle}\"\nname = \"order\"\nalias = \"main\"\nkind = \"read\"\nparams = 1\norigin = \"scan\"\n"),
        format!("\n[[stmt]]\nid = \"{id}\"\nhandle = \"{handle}\"\ntemplate = \"{text}\"\n"),
    )
}

#[test]
fn a_text_is_joined_to_its_handle_and_another_text_is_refused() {
    let (manifest, texts) = lists(TEXT);
    let read = join(&manifest, &texts).unwrap();
    assert_eq!((read.len(), read[0].text.as_str(), read[0].writes), (1, TEXT, false));
    assert_eq!((read[0].tables.join(","), read[0].columns.join("|")), ("orders".to_string(), "id|COUNT(DISTINCT a, b)|name".to_string()));
    assert!(join(&manifest, &texts.replace("orders", "secrets")).is_err(), "the text has not the id it says");
    assert!(join(&manifest, "").is_err(), "a statement without its text");
}

#[test]
fn columns_are_named_where_the_text_names_them() {
    assert_eq!(columns_of("SELECT * FROM t"), ["*"]);
    assert_eq!(columns_of("INSERT INTO t (a, `b`) VALUES (?, ?)"), ["a", "b"]);
    assert_eq!(columns_of("UPDATE t SET a = ?, b = b + ? WHERE id = ?"), ["a", "b"]);
    assert_eq!(columns_of("UPDATE t SET a = ?"), ["a"]);
    assert!(columns_of("DELETE FROM t WHERE id = ?").is_empty() && columns_of("").is_empty() && columns_of("SELECT 1").is_empty());
}

#[test]
fn a_statement_is_another_one_when_any_of_it_changes() {
    let (manifest, texts) = lists(TEXT);
    // how many values a visitor gives changes with the rules: the list may leave it out
    let manifest = manifest.replace("params = 1\n", "");
    let mark = |manifest: &str, texts: &str| join(manifest, texts).unwrap()[0].mark.clone();
    let first = mark(&manifest, &texts);
    assert_eq!(first, mark(&manifest.replace("\"order\"", "\"another name\""), &texts), "a name is a word for people");
    // the same handle and the same text: a value that was the visitor's is fixed, is fixed to something else, comes from the sign-in
    let fixed = |value: &str| format!("{texts}fixed = {{ 1 = {value} }}\n");
    let bound = |rule: &str| manifest.replace("origin = ", &format!("bind = {{ 1 = \"{rule}\" }}\norigin = "));
    let all = [first, mark(&manifest, &fixed("\"user\"")), mark(&manifest, &fixed("\"admin\"")), mark(&manifest, &fixed("1")), mark(&manifest, &fixed("\"1\"")), mark(&bound("check:user.id"), &texts), mark(&bound("set:user.id"), &texts), mark(&manifest.replace("\"main\"", "\"other\""), &texts)];
    for (at, one) in all.iter().enumerate() {
        assert!(!all[..at].contains(one), "{at}");
    }
    assert_eq!(join(&bound("check:user.id"), &texts).unwrap()[0].rules, [Rule::Check("user.id".to_string())]);
}

#[test]
fn a_write_is_a_write_whatever_the_list_calls_it() {
    let (manifest, texts) = lists("UPDATE orders SET total = ? WHERE id = ?");
    assert!(join(&manifest, &texts).is_err(), "azproxy refuses a write that is called a read");
    let session = join(&manifest.replace("\"read\"", "\"session\""), &texts);
    assert!(session.map_or(true, |read| read[0].writes));
    assert_eq!((value_text(&Value::Int(1)), value_text(&Value::Bytes(b"1".to_vec())), value_text(&Value::Bytes(vec![255]))), ("1".to_string(), "'1'".to_string(), "0xff".to_string()));
}

#[test]
fn a_table_of_another_database_is_not_called_a_table_of_the_page() {
    let (manifest, texts) = lists("SELECT a.id, b.name FROM orders a JOIN `Other`.`users` b ON b.id = a.id WHERE a.id = ?");
    assert_eq!(join(&manifest, &texts).unwrap()[0].tables, ["orders", "other.users"]);
    let many: Vec<String> = (0..60).map(|n| format!("c{n}")).collect();
    assert_eq!(columns_of(&format!("SELECT {} FROM t", many.join(", "))), many, "no column is left out");
}
