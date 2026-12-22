use super::{apply, is_group, is_version_4, uid_of, with_uid};
use crate::doc::Doc;

const NOW: &str = "20261221T220000Z";

/// A card as a phone writes it, with what AzContacts does not know.
const RAW: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nPRODID:-//Apple Inc.//iOS 26//EN\r\nUID:abc-1\r\nN:Weber;Robin;;;\r\n\
    FN:Robin Weber\r\nitem1.TEL;type=pref;x-sim=2:+49 1\r\nitem1.X-ABLabel:Boat\r\nTEL;type=WORK;type=VOICE:+49 2\r\n\
    ADR;TYPE=HOME;LABEL=\"Weg 1\":;;Weg 1;Berlin;;10115;Germany\r\nNOTE:one\r\nNOTE:two\r\n\
    X-IMAGEHASH:zz\r\nIMPP;X-SERVICE-TYPE=XMPP:xmpp:robin@example.org\r\nREV:20250101T000000Z\r\nEND:VCARD\r\n";

/// What the app's writer makes of it.
fn model(lines: &[&str]) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\n{}\r\nUID:other\r\nPRODID:-//Azlin//AzContacts//EN\r\nEND:VCARD\r\n", lines.join("\r\n"))
}

const BEFORE: [&str; 6] = [
    "FN:Robin Weber",
    "N:Weber;Robin;;;",
    "TEL;TYPE=X-BOAT,VOICE:+49 1",
    "TEL;TYPE=WORK,VOICE:+49 2",
    "ADR;TYPE=HOME:;;Weg 1;Berlin;;10115;Germany",
    "NOTE:one\\ntwo",
];

fn edited(change: impl Fn(&str) -> String) -> String {
    let after: Vec<String> = BEFORE.iter().map(|l| change(l)).filter(|l| !l.is_empty()).collect();
    let after: Vec<&str> = after.iter().map(String::as_str).collect();
    apply(RAW, &model(&BEFORE), &model(&after), NOW).unwrap()
}

#[test]
fn nothing_changed_is_nothing_written() {
    assert_eq!(edited(str::to_string), RAW);
}

#[test]
fn a_changed_number_keeps_its_label_and_what_nobody_knows() {
    let text = edited(|l| l.replace("+49 1", "+49 3"));
    assert_eq!(
        text,
        RAW.replace("item1.TEL;type=pref;x-sim=2:+49 1", "item1.TEL;TYPE=pref;X-SIM=2:+49 3")
            .replace("REV:20250101T000000Z", "REV:20261221T220000Z")
    );
}

#[test]
fn a_changed_label_takes_apples_old_one_out() {
    let text = edited(|l| l.replace("X-BOAT", "HOME"));
    assert!(text.contains("item1.TEL;X-SIM=2;TYPE=HOME,VOICE,pref:+49 1\r\nTEL;type=WORK"), "{text}");
    assert!(!text.contains("Boat"), "{text}");
}

#[test]
fn a_phone_taken_out_goes_with_its_label_and_a_new_one_comes_after_the_last() {
    let gone = edited(|l| if l.contains("+49 1") { String::new() } else { l.to_string() });
    assert!(!gone.contains("+49 1") && !gone.contains("Boat") && gone.contains("TEL;type=WORK;type=VOICE:+49 2"), "{gone}");
    let more = edited(|l| l.replace("TEL;TYPE=WORK,VOICE:+49 2", "TEL;TYPE=WORK,VOICE:+49 2\r\nTEL;TYPE=HOME,VOICE:+49 9"));
    assert!(more.contains(":+49 2\r\nTEL;TYPE=HOME,VOICE:+49 9\r\nADR"), "{more}");
}

#[test]
fn an_address_changed_loses_the_label_made_of_the_old_one() {
    let text = edited(|l| l.replace("Weg 1;", "Weg 2;"));
    assert!(text.contains("ADR;TYPE=HOME:;;Weg 2;Berlin;;10115;Germany\r\n"), "{text}");
}

#[test]
fn two_notes_the_app_shows_as_one_are_replaced_by_the_one() {
    let text = edited(|l| l.replace("one\\ntwo", "three"));
    assert_eq!(text.matches("NOTE").count(), 1, "{text}");
    assert!(text.contains("NOTE:three\r\n"));
    let none = edited(|l| if l.starts_with("NOTE") { String::new() } else { l.to_string() });
    assert!(!none.contains("NOTE"), "{none}");
}

#[test]
fn every_line_the_app_does_not_know_survives_every_edit() {
    let edits: [&dyn Fn(&str) -> String; 5] = [
        &|l| l.replace("Robin", "Rob"),
        &|l| l.replace("+49", "0049"),
        &|l| if l.starts_with("TEL") { String::new() } else { l.to_string() },
        &|l| format!("{l}\r\nEMAIL:x{}@example.org", l.len()),
        &|l| if l.starts_with("ADR") || l.starts_with("NOTE") { String::new() } else { l.to_string() },
    ];
    for edit in edits {
        let text = edited(edit);
        for line in ["X-IMAGEHASH:zz\r\n", "IMPP;X-SERVICE-TYPE=XMPP:xmpp:robin@example.org\r\n", "UID:abc-1\r\n", "PRODID:-//Apple Inc.//iOS 26//EN\r\n"] {
            assert_eq!(text.matches(line).count(), 1, "{line} in {text}");
        }
        Doc::parse(&text).unwrap();
    }
}

#[test]
fn a_new_photo_replaces_the_old_one_whole() {
    let raw = RAW.replace("X-IMAGEHASH:zz", "PHOTO;ENCODING=b;TYPE=JPEG;X-CROP=1:AAAA");
    let before = model(&["FN:R", "PHOTO;ENCODING=b;TYPE=JPEG:AAAA"]);
    let after = model(&["FN:R", "PHOTO;ENCODING=b;TYPE=PNG:BBBB"]);
    let text = apply(&raw, &before, &after, NOW).unwrap();
    assert!(text.contains("PHOTO;ENCODING=b;TYPE=PNG:BBBB\r\n") && !text.contains("X-CROP"), "{text}");
}

#[test]
fn a_cards_version_kind_and_uid() {
    assert!(!is_version_4(RAW));
    assert!(is_version_4(&RAW.replace("3.0", "4.0")));
    assert_eq!(uid_of(RAW).as_deref(), Some("abc-1"));
    assert_eq!(uid_of("BEGIN:VCARD\r\nFN:A\r\nEND:VCARD\r\n"), None);
    let group = RAW.replace("X-IMAGEHASH:zz", "X-ADDRESSBOOKSERVER-KIND:group");
    assert!(is_group(Doc::parse(&group).unwrap().root("VCARD").unwrap()));
    assert!(!is_group(Doc::parse(RAW).unwrap().root("VCARD").unwrap()));
    let event = "BEGIN:VCALENDAR\r\nBEGIN:VTIMEZONE\r\nTZID:X\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:1\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:1\r\nRECURRENCE-ID:20260101\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let copy = with_uid(event, "2").unwrap();
    assert_eq!(copy, event.replace("UID:1", "UID:2"));
    assert_eq!(uid_of(&copy).as_deref(), Some("2"));
}

/// An empty line behind the one with the words goes, and nothing beside it.
#[test]
fn an_empty_line_makes_way_and_its_neighbours_stay() {
    let raw = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:1\r\nN:Weber;Ann;;;\r\nFN:Ann Weber\r\nTITLE:Chef\r\nX-A:1\r\nTITLE:\r\nX-B:2\r\nEND:VCARD\r\n";
    let before = "BEGIN:VCARD\r\nVERSION:3.0\r\nTITLE:Chef\r\nEND:VCARD\r\n";
    let text = super::apply(raw, before, &before.replace("Chef", "Boss"), "20261221T220000Z").unwrap();
    assert_eq!(text, raw.replace("TITLE:Chef", "TITLE:Boss").replace("TITLE:\r\n", ""));
    // two of them where there was one
    let text = super::apply(raw, before, &before.replace("TITLE:Chef", "TITLE:Boss\r\nTITLE:Chair"), "20261221T220000Z").unwrap();
    assert!(text.contains("X-A:1\r\nX-B:2\r\n") && text.contains("TITLE:Boss\r\nTITLE:Chair\r\n"), "{text}");
}
