//! The header every record starts with: the fixed binary layout, the JSON form, and the order in
//! which a reader refuses what it does not know.

use crate::record::{Header, Kind, HEADER_BYTES, MAGIC, NO_KEY, SUITE_PLAIN};

fn header() -> Header {
    Header { magic: "AZX7".to_string(), fmt_ver: 2, suite: 0x0102, key_id: "00112233445566778899aabbccddeeff".to_string() }
}

#[test]
fn the_binary_header_has_the_layout_of_the_audit() {
    let bytes = header().to_bytes().unwrap();
    assert_eq!(bytes.len(), HEADER_BYTES);
    assert_eq!(&bytes[..3], &MAGIC);
    assert_eq!(bytes[3], 7, "the kind byte follows the magic");
    assert_eq!(bytes[4], 2, "the format version");
    assert_eq!(&bytes[5..7], &[0x01, 0x02], "the suite, big endian");
    assert_eq!(&bytes[7..23], &[0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]);
    assert_eq!(bytes[23], 0, "no flag is set");
}

#[test]
fn a_header_survives_the_binary_form_and_the_json_form() {
    let h = header();
    assert_eq!(Header::from_bytes(&h.to_bytes().unwrap()).unwrap(), h);
    let json = serde_json::to_string(&h).unwrap();
    assert_eq!(json, r#"{"magic":"AZX7","fmt_ver":2,"suite":258,"key_id":"00112233445566778899aabbccddeeff"}"#);
    assert_eq!(serde_json::from_str::<Header>(&json).unwrap(), h);
}

#[test]
fn a_plain_header_names_its_kind_and_is_under_no_key() {
    let h = Header::plain(Kind::File, 1);
    assert_eq!((h.magic.as_str(), h.fmt_ver, h.suite, h.key_id.as_str()), ("AZX3", 1, SUITE_PLAIN, NO_KEY));
    assert_eq!(h.kind().unwrap(), Kind::File);
}

#[test]
fn a_reader_refuses_in_a_fixed_order_and_says_what_it_met() {
    let ok = Header::plain(Kind::File, 1);
    assert!(ok.accepted(Kind::File, 1, &[SUITE_PLAIN]).is_ok());

    let wrong_magic = Header { magic: "PK34".to_string(), ..ok.clone() };
    assert_eq!(wrong_magic.accepted(Kind::File, 1, &[SUITE_PLAIN]).unwrap_err().key, "azworkspace-record-magic");

    let other_kind = Header::plain(Kind::Vault, 1);
    let words = other_kind.accepted(Kind::File, 1, &[SUITE_PLAIN]).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("found"), words.get("wanted")), ("azworkspace-record-kind", Some("5"), Some("3")));

    // an unknown suite is an error with its number: it is never skipped and never taken for another
    let unknown = Header { suite: 7, ..ok.clone() };
    let words = unknown.accepted(Kind::File, 1, &[SUITE_PLAIN]).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("suite")), ("azworkspace-record-unknown-suite", Some("7")));
    assert!(unknown.accepted(Kind::File, 1, &[SUITE_PLAIN, 7]).is_ok(), "the caller's list decides");

    let newer = Header { fmt_ver: 2, ..ok.clone() };
    let words = newer.accepted(Kind::File, 1, &[SUITE_PLAIN]).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("version"), words.get("newest")), ("azworkspace-record-too-new", Some("2"), Some("1")));
    assert_eq!(Header { fmt_ver: 0, ..ok.clone() }.accepted(Kind::File, 1, &[SUITE_PLAIN]).unwrap_err().key, "azworkspace-record-too-new");

    let bad_id = Header { key_id: "xyz".to_string(), ..ok };
    assert_eq!(bad_id.accepted(Kind::File, 1, &[SUITE_PLAIN]).unwrap_err().key, "azworkspace-record-key-id");
}

#[test]
fn bytes_that_are_not_a_header_are_refused() {
    let good = header().to_bytes().unwrap();
    assert_eq!(Header::from_bytes(&good[..10]).unwrap_err().key, "azworkspace-record-short");
    let mut wrong = good;
    wrong[0] = b'B';
    assert_eq!(Header::from_bytes(&wrong).unwrap_err().key, "azworkspace-record-magic");
    let mut unknown_kind = good;
    unknown_kind[3] = 99;
    assert_eq!(Header::from_bytes(&unknown_kind).unwrap_err().key, "azworkspace-record-magic");
    let mut flagged = good;
    flagged[23] = 1;
    assert_eq!(Header::from_bytes(&flagged).unwrap_err().key, "azworkspace-record-flags");
}

#[test]
fn every_kind_has_its_number_from_the_audit() {
    for (number, kind) in [(1, Kind::Envelope), (2, Kind::SignatureSet), (3, Kind::File), (4, Kind::Pack), (5, Kind::Vault), (6, Kind::Token), (7, Kind::KeyRecord)] {
        assert_eq!(Kind::from_number(number), Some(kind));
        assert_eq!(kind as u8, number);
    }
    assert_eq!(Kind::from_number(0), None);
    assert_eq!(Kind::from_number(8), None);
}
