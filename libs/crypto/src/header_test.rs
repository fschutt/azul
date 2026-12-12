//! The AZX header: layout, check order, JSON parts.

use super::*;

fn header(kind: Kind, fmt: u8, suite: u16) -> Header {
    Header::new(kind, fmt, SuiteId(suite), KeyId::of_bundle(SuiteId(suite), b"k"))
}

#[test]
fn the_bytes_are_the_audits_layout() {
    let h = header(Kind::Envelope, 1, 5);
    let b = h.to_bytes();
    assert_eq!(&b[..3], b"AZX");
    assert_eq!(b[3], 1);
    assert_eq!(b[4], 1);
    assert_eq!(&b[5..7], &[0, 5]);
    assert_eq!(&b[7..23], &h.key_id.0);
    assert_eq!(b[23], 0);
    assert_eq!(b.len(), HEADER_BYTES);
    assert_eq!(Header::from_bytes(&b), Ok(h));
}

#[test]
fn reading_refuses_what_it_cannot_read() {
    let good = header(Kind::File, 1, 3).to_bytes();
    assert_eq!(Header::from_bytes(&good[..23]), Err(HeaderError::Short));
    let mut bad = good;
    bad[0] = b'X';
    assert_eq!(Header::from_bytes(&bad), Err(HeaderError::BadMagic));
    let mut bad = good;
    bad[3] = 9;
    assert_eq!(Header::from_bytes(&bad), Err(HeaderError::BadKind(9)));
    let mut bad = good;
    bad[23] = 1;
    assert_eq!(Header::from_bytes(&bad), Err(HeaderError::Flags(1)));
    let mut long = good.to_vec();
    long.extend_from_slice(b"payload");
    assert!(Header::from_bytes(&long).is_ok());
}

#[test]
fn accepted_checks_kind_then_suite_then_layout() {
    let suites = [SuiteId(3), SuiteId(5)];
    let h = header(Kind::Envelope, 2, 77);
    assert_eq!(h.accepted(Kind::File, 1, &suites), Err(HeaderError::WrongKind { found: 1, wanted: 3 }));
    assert_eq!(h.accepted(Kind::Envelope, 1, &suites), Err(HeaderError::UnknownSuite(77)));
    assert_eq!(header(Kind::Envelope, 2, 3).accepted(Kind::Envelope, 1, &suites), Err(HeaderError::TooNew { found: 2, newest: 1 }));
    assert_eq!(header(Kind::Envelope, 0, 3).accepted(Kind::Envelope, 1, &suites), Err(HeaderError::TooNew { found: 0, newest: 1 }));
    assert_eq!(header(Kind::Envelope, 1, 3).accepted(Kind::Envelope, 1, &suites), Ok(()));
}

#[test]
fn the_plain_suite_is_zero_and_the_key_is_none() {
    let h = Header::plain(Kind::KeyRecord, 1);
    assert_eq!(h.suite, SUITE_PLAIN);
    assert_eq!(h.key_id.to_hex(), NO_KEY_HEX);
    assert_eq!(h.accepted(Kind::KeyRecord, 1, &[SUITE_PLAIN]), Ok(()));
    assert_eq!(h.accepted(Kind::KeyRecord, 1, &[SuiteId(3)]), Err(HeaderError::UnknownSuite(0)));
}

#[test]
fn the_json_parts_round_trip() {
    let h = header(Kind::Token, 1, 3);
    let (magic, fmt, suite, key) = h.json_parts();
    assert_eq!(magic, "AZX6");
    assert_eq!(Header::from_json_parts(&magic, fmt, suite, &key), Ok(h));
    assert_eq!(Header::from_json_parts("AZX0", 1, 3, NO_KEY_HEX), Err(HeaderError::BadKind(0)));
    assert_eq!(Header::from_json_parts("ZZZ1", 1, 3, NO_KEY_HEX), Err(HeaderError::BadMagic));
    assert_eq!(Header::from_json_parts("AZXx", 1, 3, NO_KEY_HEX), Err(HeaderError::BadMagic));
    assert_eq!(Header::from_json_parts("AZX1", 1, 3, "abc"), Err(HeaderError::BadKeyId));
}

#[test]
fn kinds_have_the_audits_numbers() {
    for (n, kind) in [(1, Kind::Envelope), (2, Kind::SignatureSet), (3, Kind::File), (4, Kind::Pack), (5, Kind::Vault), (6, Kind::Token), (7, Kind::KeyRecord)] {
        assert_eq!(Kind::from_number(n), Some(kind));
        assert_eq!(kind as u8, n);
    }
    assert_eq!(Kind::from_number(0), None);
    assert_eq!(Kind::from_number(8), None);
}
