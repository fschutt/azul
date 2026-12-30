use super::*;

const ROOM_CODE: &str = "abc-def-ghj";
const ROOM_ID: &str = "0123456789abcdefghjkmnpqrs";
const SECRET: &str = "tvwxyz0123456789abcdefghjk";

#[test]
fn only_a_link_of_the_meet_host_that_names_a_room_is_this_apps() {
    let code = format!("azlin://meet/{ROOM_CODE}");
    assert_eq!(room_link_of(&code).as_deref(), Some(code.as_str()));
    let with_secret = format!("azlin://meet/{ROOM_ID}#{SECRET}");
    assert_eq!(room_link_of(&with_secret).as_deref(), Some(with_secret.as_str()));
    // any case, with the spaces a mail leaves around it
    assert_eq!(room_link_of("  AZLIN://MEET/abc-def-ghj \n").as_deref(), Some("AZLIN://MEET/abc-def-ghj"));
}

#[test]
fn the_links_of_the_other_azlin_apps_and_other_schemes_are_left_alone() {
    assert_eq!(room_link_of("azlin://drive/abc-def-ghj"), None, "another app's host of the shared scheme");
    assert_eq!(room_link_of("azlin://meeting/abc-def-ghj"), None, "a host that only starts like ours");
    assert_eq!(room_link_of(&format!("azlin://203.0.113.7:12611/{ROOM_ID}")), None, "an address is a storage");
    assert_eq!(room_link_of("azlin://meet"), None, "no room");
    assert_eq!(room_link_of("azlin://meet/not-a-room"), None, "no room of that name");
    assert_eq!(room_link_of("https://example.org/rooms/abc-def-ghj"), None, "a web address is not declared");
    assert_eq!(room_link_of("mailto:ada@example.org"), None);
    assert_eq!(room_link_of(""), None);
}

#[test]
fn a_text_that_is_not_ascii_where_the_scheme_would_be_is_no_link_and_does_not_panic() {
    assert_eq!(room_link_of("äöüäöüäöü://meet/abc-def-ghj"), None);
    assert_eq!(room_link_of("azlin:/\u{00e4}/meet/abc-def-ghj"), None);
}

#[test]
fn a_link_over_the_limit_is_left_out() {
    let long = format!("azlin://meet/{ROOM_CODE}#{}", "a".repeat(MAX_LINK_CHARS));
    assert!(long.chars().count() > MAX_LINK_CHARS);
    assert_eq!(room_link_of(&long), None);
}

#[test]
fn the_button_of_a_link_says_what_it_does() {
    assert_eq!(link_button_key(false, false), "azmeet-copy-link", "a desktop copies");
    assert_eq!(link_button_key(false, true), "azmeet-share-link", "a phone shares");
    assert_eq!(link_button_key(true, false), "azmeet-copied");
    assert_eq!(link_button_key(true, true), "azmeet-copied", "after a copy, also where a phone shares");
}

#[test]
fn a_log_line_quotes_a_bounded_part_of_what_arrived() {
    let long = "x".repeat(10_000);
    assert_eq!(quoted(&long).chars().count(), QUOTED_CHARS);
    assert_eq!(quoted("short"), "short");
}
