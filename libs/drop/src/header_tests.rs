//! The 24 bytes: layout, and every way a reader refuses them.

use crate::{
    error::DropError,
    header::{Header, FMT_VER, HEADER_LEN, KIND_ENVELOPE},
};

fn sample() -> Header {
    Header::envelope(5, [7u8; 16])
}

#[test]
fn the_header_is_24_bytes_in_the_order_of_the_audit() {
    let bytes = sample().encode();
    assert_eq!(bytes.len(), HEADER_LEN);
    assert_eq!(&bytes[..3], b"AZX");
    assert_eq!(bytes[3], KIND_ENVELOPE);
    assert_eq!(bytes[4], FMT_VER);
    assert_eq!(&bytes[5..7], &[0, 5]);
    assert_eq!(&bytes[7..23], &[7u8; 16]);
    assert_eq!(bytes[23], 0);
}

#[test]
fn a_header_reads_back_and_the_bytes_after_it_do_not_matter() {
    let mut bytes = sample().encode().to_vec();
    bytes.extend_from_slice(b"payload");
    assert_eq!(Header::decode(&bytes), Ok(sample()));
}

#[test]
fn a_short_file_is_truncated_at_every_length() {
    let bytes = sample().encode();
    for len in 0..HEADER_LEN {
        assert_eq!(
            Header::decode(&bytes[..len]),
            Err(DropError::Truncated),
            "length {len}"
        );
    }
}

#[test]
fn another_magic_kind_version_or_flag_is_refused_with_its_number() {
    let good = sample().encode();
    let mut bad = good;
    bad[0] = b'B';
    assert_eq!(Header::decode(&bad), Err(DropError::BadMagic));
    let mut bad = good;
    bad[3] = 3;
    assert_eq!(Header::decode(&bad), Err(DropError::WrongKind(3)));
    let mut bad = good;
    bad[4] = 2;
    assert_eq!(Header::decode(&bad), Err(DropError::UnknownFormat(2)));
    let mut bad = good;
    bad[23] = 1;
    assert_eq!(Header::decode(&bad), Err(DropError::UnknownFlags(1)));
}

#[test]
fn the_suite_is_read_as_it_is_even_when_no_one_knows_it() {
    let header = Header::envelope(0xffff, [0u8; 16]);
    assert_eq!(
        Header::decode(&header.encode()).map(|h| h.suite),
        Ok(0xffff)
    );
}
