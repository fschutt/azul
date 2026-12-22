use azul_pim::content_line::ContentLine;

use super::{text_of, Doc, DocError};
use crate::limits::{DEPTH_MAX, RESOURCE_MAX};

/// A card as Apple writes it: lower-case names, folds at odd places, properties nobody knows, LF ends in
/// between and an empty line.
const ODD: &str = "BEGIN:VCARD\r\nversion:3.0\r\nPRODID:-//Apple Inc.//iOS 26//EN\r\nN:Weber;Robin;;;\r\n\
                   FN:Robin Weber\nitem1.EMAIL;type=INTERNET;type=pref:robin@exam\r\n ple.org\r\n\
                   item1.X-ABLabel:_$!<Home>!$_\r\nX-SOCIALPROFILE;TYPE=mastodon;x-user=robin:https:\r\n\t//example.social/@robin\r\n\
                   \r\nthis is no property\r\nPHOTO;ENCODING=b;TYPE=JPEG:AAAA\r\n  BBBB\r\nEND:VCARD\r\n";

#[test]
fn a_text_that_is_not_changed_is_written_as_it_was() {
    for text in [ODD, ODD.trim_end(), &ODD.replace("\r\n", "\n"), &format!("{ODD}{ODD}"), ""] {
        assert_eq!(Doc::parse(text).unwrap().to_text(), text);
    }
}

#[test]
fn a_changed_line_leaves_every_other_line_alone() {
    let mut doc = Doc::parse(ODD).unwrap();
    let card = doc.root_mut("VCARD").unwrap();
    assert_eq!(card.first("X-SOCIALPROFILE").unwrap().value, "https://example.social/@robin");
    card.set(ContentLine::text_value("FN", "Robin A. Weber"));
    // the same words again are no change
    card.set(ContentLine::new("N", "Weber;Robin;;;"));
    assert_eq!(doc.to_text(), ODD.replace("FN:Robin Weber\n", "FN:Robin A. Weber\r\n"));
}

#[test]
fn a_new_line_goes_before_the_components() {
    let text = "BEGIN:VEVENT\r\nUID:1\r\nBEGIN:VALARM\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\nEND:VEVENT\r\n";
    let mut doc = Doc::parse(text).unwrap();
    doc.root_mut("VEVENT").unwrap().push(ContentLine::text_value("SUMMARY", "Tea, at 5"));
    assert_eq!(doc.to_text(), text.replace("UID:1\r\n", "UID:1\r\nSUMMARY:Tea\\, at 5\r\n"));
}

#[test]
fn a_line_after_a_text_without_a_last_line_end_starts_a_line_of_its_own() {
    let mut doc = Doc::parse("BEGIN:VCARD\r\nFN:A\r\nEND:VCARD").unwrap();
    let other = Doc::parse("BEGIN:VCARD\r\nFN:B\r\nEND:VCARD\r\n").unwrap();
    doc.nodes.extend(other.nodes);
    assert_eq!(doc.to_text(), "BEGIN:VCARD\r\nFN:A\r\nEND:VCARD\r\nBEGIN:VCARD\r\nFN:B\r\nEND:VCARD\r\n");
}

#[test]
fn a_fold_that_cuts_a_character_is_joined() {
    let whole = "BEGIN:VCARD\r\nFN:Jürgen\r\nEND:VCARD\r\n";
    let at = whole.find('ü').unwrap();
    let mut bytes = whole.as_bytes().to_vec();
    bytes.splice(at + 1..at + 1, *b"\r\n ");
    assert!(std::str::from_utf8(&bytes).is_err());
    assert_eq!(text_of(&bytes).unwrap(), whole);
    assert_eq!(text_of(b"FN:J\xfcrgen"), Err(DocError::NotText), "Latin-1 is not guessed at");
    assert_eq!(text_of("\u{feff}FN:A".as_bytes()).unwrap(), "FN:A");
}

#[test]
fn a_hostile_text_is_refused() {
    assert_eq!(Doc::parse("BEGIN:VCARD\r\nFN:A\r\n").unwrap_err(), DocError::Broken);
    assert_eq!(Doc::parse("END:VCARD\r\n").unwrap_err(), DocError::Broken);
    assert_eq!(Doc::parse("BEGIN:VCARD\r\nEND:VEVENT\r\n").unwrap_err(), DocError::Broken);
    let deep = "BEGIN:VEVENT\r\n".repeat(DEPTH_MAX + 1);
    assert_eq!(Doc::parse(&deep).unwrap_err(), DocError::TooDeep);
    assert_eq!(text_of(&vec![b'a'; RESOURCE_MAX + 1]), Err(DocError::TooLarge));
}
