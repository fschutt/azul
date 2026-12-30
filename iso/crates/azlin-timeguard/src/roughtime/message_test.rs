//! Tables that are well formed, and every way in which one is not.

use super::*;

fn words(numbers: &[u32]) -> Vec<u8> {
    numbers
        .iter()
        .flat_map(|number| number.to_le_bytes())
        .collect()
}

const fn number(tag: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*tag)
}

const VER: u32 = number(b"VER\0");
const NONC: u32 = number(b"NONC");
const TYPE: u32 = number(b"TYPE");

/// A message with these words as its values.
fn fault(table: &[u32]) -> MessageFault {
    Message::parse(&words(table)).expect_err("it is refused")
}

#[test]
fn values_are_found_by_name() {
    let bytes = words(&[3, 4, 12, VER, NONC, TYPE, 1, 2, 3, 0]);
    let message = Message::parse(&bytes).unwrap();
    assert_eq!(message.get(Tag::VER), Some(words(&[1]).as_slice()));
    assert_eq!(message.get(Tag::NONC), Some(words(&[2, 3]).as_slice()));
    assert_eq!(message.get(Tag::TYPE), Some(words(&[0]).as_slice()));
    assert_eq!(message.get(Tag::SIG), None);
}

#[test]
fn a_value_can_be_empty() {
    let bytes = words(&[2, 0, VER, NONC, 7]);
    let message = Message::parse(&bytes).unwrap();
    assert_eq!(message.get(Tag::VER), Some([].as_slice()));
    assert_eq!(message.get(Tag::NONC), Some(words(&[7]).as_slice()));
    let bytes = words(&[1, VER]);
    assert_eq!(
        Message::parse(&bytes).unwrap().get(Tag::VER),
        Some([].as_slice())
    );
}

#[test]
fn a_name_that_is_not_known_is_skipped() {
    let bytes = words(&[2, 4, VER, number(b"XYZ\0"), 1, 9]);
    assert_eq!(
        Message::parse(&bytes).unwrap().get(Tag::VER),
        Some(words(&[1]).as_slice())
    );
}

#[test]
fn a_table_that_is_not_well_formed_is_refused() {
    assert_eq!(fault(&[]), MessageFault::TableIsCut);
    assert_eq!(fault(&[0]), MessageFault::Empty);
    assert_eq!(fault(&[0, 1, 2]), MessageFault::Empty);
    // A table for a billion values is refused at its first number.
    assert_eq!(
        fault(&[1_000_000_000]),
        MessageFault::TooManyTags(1_000_000_000)
    );
    assert_eq!(
        fault(&[u32::MAX, 1, 2]),
        MessageFault::TooManyTags(u32::MAX)
    );
    assert_eq!(fault(&[33]), MessageFault::TooManyTags(33));
    assert_eq!(fault(&[2, 4, VER]), MessageFault::TableIsCut);

    assert_eq!(fault(&[2, 3, VER, NONC, 1, 2]), MessageFault::Crooked(1));
    assert_eq!(
        fault(&[3, 8, 4, VER, NONC, TYPE, 1, 2, 3]),
        MessageFault::PlacesNotAscending(2)
    );
    assert_eq!(
        fault(&[2, 12, VER, NONC, 1, 2]),
        MessageFault::PastTheEnd(1)
    );
    assert_eq!(
        fault(&[2, u32::MAX - 3, VER, NONC, 1, 2]),
        MessageFault::PastTheEnd(1)
    );

    assert_eq!(
        fault(&[2, 4, NONC, VER, 1, 2]),
        MessageFault::TagsNotAscending(1)
    );
    assert_eq!(
        fault(&[2, 4, VER, VER, 1, 2]),
        MessageFault::TagsNotAscending(1)
    );
}

#[test]
fn a_tag_is_one_to_four_capital_letters() {
    for good in [b"A\0\0\0", b"AB\0\0", b"ABC\0", b"ABCD"] {
        assert!(
            Message::parse(&words(&[1, number(good)])).is_ok(),
            "{good:?}"
        );
    }
    for bad in [
        b"\0\0\0\0",
        b"\0ABC",
        b"A\0B\0",
        b"abcd",
        b"AB C",
        b"AB1\0",
        b"ABC\xff",
    ] {
        assert_eq!(fault(&[1, number(bad)]), MessageFault::BadTag(0), "{bad:?}");
    }
}

#[test]
fn every_tag_of_the_rfc_has_its_number() {
    // The table in section 12.3.
    let table = [
        (Tag::SIG, 0x0047_4953),
        (Tag::VER, 0x0052_4556),
        (Tag::SRV, 0x0056_5253),
        (Tag::NONC, 0x434e_4f4e),
        (Tag::DELE, 0x454c_4544),
        (Tag::TYPE, 0x4550_5954),
        (Tag::PATH, 0x4854_4150),
        (Tag::RADI, 0x4944_4152),
        (Tag::PUBK, 0x4b42_5550),
        (Tag::MIDP, 0x5044_494d),
        (Tag::SREP, 0x5045_5253),
        (Tag::VERS, 0x5352_4556),
        (Tag::MINT, 0x544e_494d),
        (Tag::ROOT, 0x544f_4f52),
        (Tag::CERT, 0x5452_4543),
        (Tag::MAXT, 0x5458_414d),
        (Tag::INDX, 0x5844_4e49),
        (Tag::ZZZZ, 0x5a5a_5a5a),
    ];
    for (tag, number) in table {
        assert_eq!(tag.number(), number, "{tag}");
        assert!(tag.is_well_formed());
    }
    assert_eq!(Tag::SIG.to_string(), "SIG");
}

#[test]
fn what_is_written_is_read_back() {
    let bytes = pack(&[
        (Tag::TYPE, &[1, 0, 0, 0]),
        (Tag::VER, &[2, 0, 0, 0, 3, 0, 0, 0]),
        (Tag::PATH, &[]),
    ]);
    let message = Message::parse(&bytes).unwrap();
    assert_eq!(
        message.get(Tag::VER),
        Some([2, 0, 0, 0, 3, 0, 0, 0].as_slice())
    );
    assert_eq!(message.get(Tag::TYPE), Some([1, 0, 0, 0].as_slice()));
    assert_eq!(message.get(Tag::PATH), Some([].as_slice()));
}
