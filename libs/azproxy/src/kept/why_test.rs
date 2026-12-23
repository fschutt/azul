use super::*;

#[test]
fn a_reason_names_the_cookie_and_nothing_of_its_value() {
    let why = Why::sets_cookie("pvc_visits[0]=1700000000b17; expires=Wed; path=/; HttpOnly");
    assert_eq!((why.word(), why.name(), why.to_string().as_str()), ("sets-cookie", Some("pvc_visits[0]"), "sets the cookie pvc_visits[0]"));
    assert_eq!(cookie_name(" seen = 1"), "seen");
    assert_eq!(cookie_name("without; Path=/"), "without");
}

/// A name comes from outside: from an address, or from an app.
#[test]
fn a_name_from_outside_is_short_and_has_no_letters_that_move_the_cursor() {
    assert_eq!(Why::query("a\u{1b}[31m\nb c").name(), Some("a[31mbc"));
    assert_eq!(Why::query(&"x".repeat(5_000)).name().map(str::len), Some(MOST_NAME));
}
