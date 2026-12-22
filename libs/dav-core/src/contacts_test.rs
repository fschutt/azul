use azcontacts_core::contact::Labeled;

use super::{contact_of, created, edited};

const NOW: &str = "20261221T220000Z";
const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nPRODID:-//Apple Inc.//macOS 26//EN\r\nUID:ABC:123/x\r\nN:Müller;Jürgen;;;\r\nFN:Jürgen Müller\r\n\
    item1.TEL;type=pref:+49 1\r\nitem1.X-ABLabel:Boot\r\nEMAIL;type=INTERNET;type=HOME:j@example.org\r\n\
    ADR;type=HOME:;;Weg 1;Köln;;50667;Deutschland\r\nORG:Werft\\, Nord;Bau;Lack\r\nBDAY;X-APPLE-OMIT-YEAR=1604:1604-03-14\r\n\
    NOTE:eins\\nzwei\r\nPHOTO;ENCODING=b;TYPE=JPEG:AAAA\r\n BBBB\r\nCATEGORIES:Boot,Freunde\r\n\
    X-SOCIALPROFILE;type=mastodon:https://example.social/@j\r\nX-UNKNOWN;A=\"b;c\":1\\;2\r\nEND:VCARD\r\n";

#[test]
fn a_contact_that_is_not_changed_changes_no_byte_of_its_card() {
    for text in [CARD.to_string(), CARD.replace("VERSION:3.0", "VERSION:4.0")] {
        let contact = contact_of("id-1", &text).unwrap();
        assert_eq!((contact.uid.as_str(), contact.given.as_str(), contact.phones[0].label.as_str()), ("id-1", "Jürgen", "boot"));
        assert_eq!(edited("id-1", &text, &contact, NOW).unwrap(), text);
    }
}

#[test]
fn every_field_the_form_has_can_change_and_the_rest_stays() {
    let mut after = contact_of("id-1", CARD).unwrap();
    after.family = "Meier".into();
    after.phones.push(Labeled::new("work", "+49 2"));
    after.emails[0].value = "jm@example.org".into();
    after.addresses[0].street = "Weg 2".into();
    after.department = "Lack".into();
    after.notes = "drei; vier".into();
    after.groups.push("Neu".into());
    after.favorite = true;
    let text = edited("id-1", CARD, &after, NOW).unwrap();
    let back = contact_of("id-1", &text).unwrap();
    assert_eq!(back, after, "{text}");
    for line in ["UID:ABC:123/x\r\n", "PHOTO;ENCODING=b;TYPE=JPEG:AAAA\r\n BBBB\r\n", "X-UNKNOWN;A=\"b;c\":1\\;2\r\n", "item1.TEL;type=pref:+49 1\r\nitem1.X-ABLabel:Boot\r\n", "X-SOCIALPROFILE;type=mastodon:https://example.social/@j\r\n", "BDAY;X-APPLE-OMIT-YEAR=1604:1604-03-14\r\n"] {
        assert!(text.contains(line), "{line:?} in {text}");
    }
}

#[test]
fn taking_things_out() {
    let mut after = contact_of("id-1", CARD).unwrap();
    after.phones.clear();
    after.photo.clear();
    after.birthday = None;
    after.notes.clear();
    let text = edited("id-1", CARD, &after, NOW).unwrap();
    for gone in ["TEL", "Boot\r\n", "PHOTO", "BDAY", "NOTE"] {
        assert!(!text.contains(gone), "{gone} in {text}");
    }
    assert!(text.contains("CATEGORIES:Boot,Freunde"));
}

#[test]
fn a_group_of_people_is_no_contact() {
    assert!(contact_of("x", &CARD.replace("NOTE:eins\\nzwei", "X-ADDRESSBOOKSERVER-KIND:group")).is_none());
    assert!(contact_of("x", "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n").is_none());
    assert!(contact_of("x", "BEGIN:VCARD\r\n").is_none());
}

#[test]
fn a_new_contact_is_written_in_the_version_the_book_takes() {
    let contact = contact_of("", CARD).unwrap();
    let (old, new) = (created(&contact, false), created(&contact, true));
    assert!(old.contains("VERSION:3.0") && new.contains("VERSION:4.0"));
    assert!(crate::card::uid_of(&old).is_some_and(|uid| azul_storage::ids::is_uuid(&uid)), "{old}");
}
