use super::*;

fn key(scope: &str) -> Scoped<String> {
    Scoped::new(scope.to_string(), SecretText::new("Kestrel-7"))
}

#[test]
fn a_key_for_something_else_is_neither_the_key_nor_nothing() {
    let typed = key("a.test");
    assert_eq!(Typed::of(Some(&typed), &"a.test".to_string()), Typed::Here(&typed));
    assert_eq!(Typed::of(Some(&typed), &"b.test".to_string()), Typed::Elsewhere(&"a.test".to_string()));
    assert_eq!(Typed::of(None, &"a.test".to_string()), Typed::Nothing);
}

#[test]
fn a_request_is_made_of_both() {
    let made = key("a.test").with(|scope, text| format!("{scope} {}", text.len()));
    assert_eq!(made, "a.test 9");
}

#[test]
fn what_is_read_again_stays_for_the_same_scope() {
    let short = key("a.test").try_map(|_, text| Ok::<_, ()>(Some(SecretText::new(&text[..7])))).unwrap().unwrap();
    assert_eq!(short, Scoped::new("a.test".to_string(), SecretText::new("Kestrel")));
    assert_eq!(key("a.test").try_map(|_, _| Err("no key")), Err("no key"));
    assert_eq!(key("a.test").try_map(|_, _| Ok::<_, ()>(None)), Ok(None));
}

#[test]
fn the_scope_is_printed_and_the_key_is_not() {
    let shown = format!("{:?}", key("a.test"));
    assert!(shown.contains("a.test") && !shown.contains("Kestrel"), "{shown}");
}
