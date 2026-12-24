use serde_json::json;

use super::*;

#[test]
fn a_person_gets_one_entry_a_line_and_a_line_break_at_the_end() {
    let value = json!({ "b": [1, { "c": null }], "a": "one" });
    let text = pretty(&value);
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), value);
    assert!(text.contains("\n  \"a\": \"one\"") && text.contains("\n    {\n      \"c\": null\n    }\n  ]"), "{text}");
    assert!(text.starts_with("{\n") && text.ends_with("}\n") && !text.ends_with("\n\n"));
    assert_eq!(text, pretty(&value), "the same order each time");
    assert_eq!(pretty(&json!([])), "[]\n");
}
