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
