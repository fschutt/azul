//! What is told from the lists of Cloudflare without a call.

use super::*;

fn list(rights: &[&str]) -> Vec<String> {
    rights.iter().map(|r| (*r).to_string()).collect()
}

#[test]
fn the_right_to_change_is_not_guessed() {
    assert_eq!(right_to_change(&list(&["#zone:read", DNS_READ, DNS_EDIT]), Right::Yes), Right::Yes);
    assert_eq!(right_to_change(&list(&["#zone:read", DNS_READ]), Right::Yes), Right::No);
    assert_eq!(right_to_change(&list(&["#zone:read"]), Right::Yes), Right::NotKnown);
    assert_eq!(right_to_change(&list(&["#zone:read", DNS_EDIT]), Right::No), Right::No);
}

#[test]
fn more_than_needed_is_named() {
    assert_eq!(extent_of(&list(&["#zone:read", DNS_READ, DNS_EDIT]), 0), Extent::JustEnough);
    assert_eq!(extent_of(&list(&["#zone:read"]), 2), Extent::More { other_zones: 2, rights: Vec::new() });
    assert_eq!(extent_of(&list(&["#zone:read", "#ssl:edit"]), 0), Extent::More { other_zones: 0, rights: list(&["#ssl:edit"]) });
}

#[test]
fn a_pasted_text_is_a_token_or_nothing_is_sent() {
    assert_eq!(token_of("  abc_DEF-123\n"), Ok("abc_DEF-123"));
    assert_eq!(token_of("Bearer abc"), Ok("abc"));
    assert_eq!(token_of("  "), Err(TokenText::Empty));
    assert_eq!(token_of("ab cd"), Err(TokenText::NotAToken));
    assert_eq!(token_of("ab\r\nX: y"), Err(TokenText::NotAToken));
    assert_eq!(token_of(&"a".repeat(MAX_TOKEN_CHARS + 1)), Err(TokenText::NotAToken));
}
