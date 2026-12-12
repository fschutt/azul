use super::*;

#[test]
fn an_object_of_strings_is_the_bindings() {
    let found = parse(r#"{"Ctrl+Alt+K": "kill-line", "Meta+R": ""}"#).unwrap();
    assert_eq!(found.len(), 2);
    assert!(found.contains(&("Ctrl+Alt+K".to_string(), "kill-line".to_string())));
    assert!(found.contains(&("Meta+R".to_string(), String::new())), "an empty command takes the chord away");
}

#[test]
fn the_new_files_template_is_an_empty_object() {
    assert_eq!(parse(TEMPLATE).unwrap(), Vec::new());
    assert_eq!(parse("  {}  ").unwrap(), Vec::new());
}

#[test]
fn text_that_is_not_an_object_of_strings_says_so() {
    assert!(parse("[1, 2]").is_err());
    assert!(parse("{\"Ctrl+K\": 3}").unwrap_err().contains("Ctrl+K"));
    assert!(parse("{ not json").is_err());
    assert!(parse("").is_err());
}

#[test]
fn more_bindings_than_the_limit_are_cut() {
    let mut text = String::from("{");
    for i in 0..MAX_USER_BINDINGS + 50 {
        if i > 0 {
            text.push(',');
        }
        text.push_str(&format!("\"F{i}\": \"save\""));
    }
    text.push('}');
    assert_eq!(parse(&text).unwrap().len(), MAX_USER_BINDINGS);
}
