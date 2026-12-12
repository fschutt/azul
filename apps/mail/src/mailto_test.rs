use super::*;

fn parsed(link: &str) -> Mailto {
    parse(link).unwrap_or_else(|| panic!("{link:?} is a mailto link"))
}

#[test]
fn a_plain_address_is_the_recipient() {
    let m = parsed("mailto:ada@example.org");
    assert_eq!(m.to, vec!["ada@example.org"]);
    assert!(m.cc.is_empty() && m.bcc.is_empty());
    assert_eq!((m.subject.as_str(), m.body.as_str()), ("", ""));
    assert!(m.cut.is_empty());
}

#[test]
fn the_scheme_is_any_case_and_a_double_slash_is_allowed() {
    assert_eq!(parsed("MAILTO:ada@example.org").to, vec!["ada@example.org"]);
    assert_eq!(parsed("  mailto://ada@example.org ").to, vec!["ada@example.org"]);
}

#[test]
fn a_bare_mailto_is_an_empty_message() {
    assert_eq!(parsed("mailto:"), Mailto::default());
}

#[test]
fn several_addresses_are_split_at_the_commas_as_written() {
    let m = parsed("mailto:ada@example.org,ben@example.org,%22Doe%2C%20Jo%22%20%3Cjo@example.org%3E");
    assert_eq!(m.to, vec!["ada@example.org", "ben@example.org", "\"Doe, Jo\" <jo@example.org>"]);
}

#[test]
fn header_fields_are_decoded_and_a_plus_stays_a_plus() {
    let m = parsed("mailto:ada@example.org?subject=Seeds%20for%20Ada&body=Hello%20Ada%2C%0D%0ASee%20you%21%20a+b");
    assert_eq!(m.subject, "Seeds for Ada");
    assert_eq!(m.body, "Hello Ada,\nSee you! a+b");
}

#[test]
fn utf8_is_decoded_and_a_broken_byte_is_a_replacement_character() {
    assert_eq!(parsed("mailto:?subject=Gr%C3%BC%C3%9Fe").subject, "Grüße");
    assert_eq!(parsed("mailto:?subject=a%FFb").subject, "a\u{fffd}b");
}

#[test]
fn a_percent_without_two_hex_digits_stays_as_it_is() {
    assert_eq!(parsed("mailto:?subject=100%25%20and%").subject, "100% and%");
    assert_eq!(parsed("mailto:?subject=%4").subject, "%4");
    assert_eq!(parsed("mailto:?subject=%zz").subject, "%zz");
}

#[test]
fn to_cc_and_bcc_fields_add_to_the_recipients() {
    let m = parsed("mailto:ada@example.org?to=ben@example.org&cc=cy@example.org,di@example.org&bcc=ed@example.org&CC=fay@example.org");
    assert_eq!(m.to, vec!["ada@example.org", "ben@example.org"]);
    assert_eq!(m.cc, vec!["cy@example.org", "di@example.org", "fay@example.org"]);
    assert_eq!(m.bcc, vec!["ed@example.org"]);
}

#[test]
fn the_first_subject_and_the_first_body_win() {
    let m = parsed("mailto:?subject=one&subject=two&body=first&body=second");
    assert_eq!((m.subject.as_str(), m.body.as_str()), ("one", "first"));
}

#[test]
fn a_link_never_attaches_a_file_or_sets_another_header() {
    let m = parsed("mailto:ada@example.org?attach=/etc/passwd&attachment=C:%5Csecret.txt&in-reply-to=%3Cx@y%3E&x-evil=1&subject=Hi");
    assert_eq!(m.subject, "Hi");
    assert_eq!(m.to, vec!["ada@example.org"]);
    assert!(m.cc.is_empty() && m.bcc.is_empty() && m.body.is_empty());
}

#[test]
fn a_line_break_in_an_address_or_the_subject_cannot_start_another_header() {
    let m = parsed("mailto:ada@example.org%0D%0ABcc:%20evil@example.org?subject=Hi%0D%0ABcc:%20evil@example.org");
    assert_eq!(m.to, vec!["ada@example.orgBcc: evil@example.org"]);
    assert_eq!(m.subject, "HiBcc: evil@example.org");
    assert!(m.bcc.is_empty(), "no Bcc came out of a line break");
}

#[test]
fn the_body_keeps_its_lines_and_tabs_and_loses_other_control_characters() {
    let m = parsed("mailto:?body=a%09b%0D%0Ac%0Ad%0De%07f");
    assert_eq!(m.body, "a\tb\nc\nd\nef");
}

#[test]
fn a_fragment_is_not_part_of_the_message() {
    assert_eq!(parsed("mailto:ada@example.org?subject=Hi#top").subject, "Hi");
}

#[test]
fn a_field_takes_sixteen_addresses_and_the_cut_is_told() {
    let many: Vec<String> = (0..20).map(|i| format!("p{i}@example.org")).collect();
    let m = parsed(&format!("mailto:{}", many.join(",")));
    assert_eq!(m.to.len(), MAX_ADDRESSES);
    assert_eq!(m.to[15], "p15@example.org");
    assert_eq!(m.cut, vec![Cut::Addresses]);
}

#[test]
fn a_long_subject_is_cut_at_a_character() {
    let long = "ä".repeat(MAX_SUBJECT_CHARS + 5);
    let m = parsed(&format!("mailto:?subject={long}"));
    assert_eq!(m.subject.chars().count(), MAX_SUBJECT_CHARS);
    assert_eq!(m.cut, vec![Cut::Subject]);
}

#[test]
fn a_long_body_is_cut_at_a_character_and_the_cut_is_told() {
    // 3-byte characters: the cap falls inside one
    let long = "€".repeat(MAX_BODY_BYTES / 3 + 10);
    let m = parsed(&format!("mailto:?body={long}"));
    assert!(m.body.len() <= MAX_BODY_BYTES);
    assert!(m.body.len() > MAX_BODY_BYTES - 3);
    assert!(m.body.chars().all(|c| c == '€'));
    assert_eq!(m.cut, vec![Cut::Body]);
}

#[test]
fn all_the_cuts_are_told_in_order() {
    let many: Vec<String> = (0..17).map(|i| format!("p{i}@example.org")).collect();
    let long = "x".repeat(MAX_SUBJECT_CHARS + 1);
    let body = "y".repeat(MAX_BODY_BYTES + 1);
    let m = parsed(&format!("mailto:{}?subject={long}&body={body}", many.join(",")));
    assert_eq!(m.cut, vec![Cut::Addresses, Cut::Subject, Cut::Body]);
}

#[test]
fn what_is_no_mailto_link_is_none_and_so_is_a_link_that_is_too_long() {
    assert_eq!(parse("https://example.org/"), None);
    assert_eq!(parse("mail:ada@example.org"), None);
    assert_eq!(parse(""), None);
    assert_eq!(parse("mailtö:x"), None);
    let huge = format!("mailto:?body={}", "a".repeat(MAX_LINK_BYTES));
    assert_eq!(parse(&huge), None);
}
