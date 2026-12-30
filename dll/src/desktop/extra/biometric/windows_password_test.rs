//! An account without a password proves nothing about who sits at the computer, and "not known" is no proof either.

use super::Line;

/// `KerbInteractiveLogon`: a password.
const PASSWORD: Option<u32> = Some(2);

#[test]
fn a_line_that_cannot_be_read_is_not_taken_for_a_password() {
    assert_eq!(Line::of(PASSWORD, None), Line::NotKnown);
    assert_eq!(Line::of(None, None), Line::NotKnown);
}

#[test]
fn an_empty_line_a_password_and_a_card_are_told_apart() {
    assert_eq!(Line::of(PASSWORD, Some(true)), Line::Blank);
    assert_eq!(Line::of(PASSWORD, Some(false)), Line::Typed);
    // KerbCertificateLogon: Windows unpacks no password from a card
    assert_eq!(Line::of(Some(13), None), Line::Card);
}
