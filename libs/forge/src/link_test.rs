//! The `Link` header: the four relations, quoting, order, junk, and the length cap.

use super::*;

#[test]
fn github_pages_give_next_and_last() {
    let links = parse(
        "<https://api.github.com/repositories/1/issues?page=2>; rel=\"next\", \
         <https://api.github.com/repositories/1/issues?page=9>; rel=\"last\"",
    );
    assert_eq!(
        links.next.as_deref(),
        Some("https://api.github.com/repositories/1/issues?page=2")
    );
    assert_eq!(
        links.last.as_deref(),
        Some("https://api.github.com/repositories/1/issues?page=9")
    );
    assert_eq!(links.prev, None);
}

#[test]
fn all_four_relations_are_read() {
    let links = parse(
        "<https://h/a?page=1>; rel=\"first\", <https://h/a?page=2>; rel=\"prev\", \
         <https://h/a?page=4>; rel=\"next\", <https://h/a?page=9>; rel=\"last\"",
    );
    assert_eq!(links.first.as_deref(), Some("https://h/a?page=1"));
    assert_eq!(links.prev.as_deref(), Some("https://h/a?page=2"));
    assert_eq!(links.next.as_deref(), Some("https://h/a?page=4"));
    assert_eq!(links.last.as_deref(), Some("https://h/a?page=9"));
}

#[test]
fn gitlab_unquoted_and_reordered_relations() {
    let links = parse("<https://gitlab.com/api/v4/x?page=3>; rel=next, <https://gitlab.com/api/v4/x?page=1>; rel=first");
    assert_eq!(links.next.as_deref(), Some("https://gitlab.com/api/v4/x?page=3"));
    assert_eq!(links.first.as_deref(), Some("https://gitlab.com/api/v4/x?page=1"));
}

#[test]
fn two_relations_in_one_value_both_count() {
    let links = parse("<https://h/x?page=2>; rel=\"next last\"");
    assert_eq!(links.next.as_deref(), Some("https://h/x?page=2"));
    assert_eq!(links.last.as_deref(), Some("https://h/x?page=2"));
}

#[test]
fn junk_is_skipped_not_an_error() {
    assert_eq!(parse(""), Links::default());
    assert_eq!(parse("nothing here"), Links::default());
    assert_eq!(parse("<unterminated; rel=\"next\""), Links::default());
    assert_eq!(parse("<https://h/x>; title=\"x\""), Links::default());
}

#[test]
fn an_overlong_url_is_dropped() {
    let long = format!("<https://h/{}>; rel=\"next\"", "a".repeat(MAX_URL_LEN + 1));
    assert_eq!(parse(&long).next, None);
}

#[test]
fn the_first_link_of_a_relation_wins() {
    let links = parse("<https://h/one>; rel=\"next\", <https://h/two>; rel=\"next\"");
    assert_eq!(links.next.as_deref(), Some("https://h/one"));
}
