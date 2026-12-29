//! Bytes from somebody who wants something else than an answer.

use azlin_wire::{
    bad::Bad,
    scan,
    shape::{Field, Kind},
};

use crate::{
    bytes::{any_header, extreme, head, starts, Dice, ARRAY, BYTES, MAP, NUMBER, TEXT},
    memory::taken_by,
    samples::rows,
};

/// The look at the shape finds the key in every header. Some headers are as long as their verb ever needs, `ping` with its one byte for example:
/// one more field makes them too long, and that is refused before anybody looks at a key.
#[test]
fn an_unknown_field_is_refused() {
    for row in rows() {
        let fields = row.bytes[0] & 0x1f;
        assert!(
            fields < 23,
            "{}: the count of the fields stands in the first byte",
            row.name
        );
        let last = row.fields.last().map_or(0, |field| field.key);
        let more = |front: &[u8], back: &[u8]| {
            [&[row.bytes[0] + 1][..], front, &row.bytes[1..], back].concat()
        };

        let mut after = Vec::new();
        head(NUMBER, last + 1, &mut after);
        after.push(0);
        // Key 0 lists in a signed document what a reader must understand. A header has none.
        for (bytes, key) in [(more(&[], &after), last + 1), (more(&[0, 0x80], &[]), 0)] {
            let unknown = Bad::UnknownKey { key };
            assert_eq!(
                scan::check(&bytes, row.fields),
                Err(unknown),
                "{}",
                row.name
            );
            let length = bytes.len() as u64;
            let refused = if length > row.most {
                Bad::TooLong {
                    bytes: length,
                    most: row.most,
                }
            } else {
                unknown
            };
            assert_eq!((row.again)(&bytes), Err(refused), "{}", row.name);
        }
    }
}

#[test]
fn a_field_that_has_to_be_there_is_missed() {
    for row in rows() {
        let must = row
            .fields
            .iter()
            .find(|field| field.need == azlin_wire::shape::Need::Must);
        let expected = must.map_or(Ok(vec![0xa0]), |field| {
            Err(Bad::Missing { field: field.name })
        });
        assert_eq!((row.again)(&[0xa0]), expected, "{}", row.name);
    }
}

/// For each value that has a limit: the header up to it, and then a length or a number that is over the limit. Nothing comes after it.
fn over_the_limits(
    kind: &Kind,
    field: &'static str,
    before: &[u8],
    found: &mut Vec<(Vec<u8>, &'static str)>,
) {
    let mut say = |kind: u8, most: u64| {
        for number in [most.checked_add(1), (most < u64::MAX).then_some(u64::MAX)]
            .into_iter()
            .flatten()
        {
            let mut bytes = before.to_vec();
            head(kind, number, &mut bytes);
            found.push((bytes, field));
        }
    };
    match kind {
        Kind::Number { most, .. } => say(NUMBER, *most),
        Kind::Exactly(most) | Kind::Bytes { most, .. } => say(BYTES, u64::from(*most)),
        Kind::Text { most, .. } => say(TEXT, u64::from(*most)),
        Kind::Word(_) => {}
        Kind::Choice(cases) => {
            for case in *cases {
                let mut before = before.to_vec();
                head(ARRAY, case.parts.len() as u64 + 1, &mut before);
                head(NUMBER, case.number, &mut before);
                for part in case.parts {
                    over_the_limits(&part.kind, part.name, &before, found);
                    extreme(&part.kind, false, &mut before);
                }
            }
        }
        Kind::List { most, of, .. } => {
            say(ARRAY, u64::from(*most));
            let mut before = before.to_vec();
            head(ARRAY, u64::from(*most), &mut before);
            over_the_limits(of, field, &before, found);
        }
        Kind::Row(kinds) => {
            let mut before = before.to_vec();
            head(ARRAY, kinds.len() as u64, &mut before);
            for kind in *kinds {
                over_the_limits(kind, field, &before, found);
                extreme(kind, false, &mut before);
            }
        }
        Kind::Group(fields) => over_the_limits_of(fields, before, found),
    }
}

fn over_the_limits_of(fields: &[Field], before: &[u8], found: &mut Vec<(Vec<u8>, &'static str)>) {
    let mut before = before.to_vec();
    head(MAP, fields.len() as u64, &mut before);
    for field in fields {
        head(NUMBER, field.key, &mut before);
        over_the_limits(&field.kind, field.name, &before, found);
        extreme(&field.kind, false, &mut before);
    }
}

#[test]
fn a_field_over_its_limit_is_refused_before_memory_is_taken() {
    let mut checked = 0;
    for row in rows() {
        let mut headers = Vec::new();
        over_the_limits_of(row.fields, &[], &mut headers);
        for (header, field) in headers {
            let (taken, answer) = taken_by(|| (row.again)(&header));
            // A number of nine bytes alone can be more than a header of a few words may have.
            let length = header.len() as u64;
            let expected = if length > row.most {
                Bad::TooLong {
                    bytes: length,
                    most: row.most,
                }
            } else {
                Bad::OverLimit { field }
            };
            assert_eq!(answer, Err(expected), "{}: {header:02x?}", row.name);
            assert_eq!(
                taken, 0,
                "{}, `{field}`: memory was taken for a header that is refused",
                row.name
            );
            checked += 1;
        }
    }
    assert!(checked > 100, "only {checked} limits were found");
}

#[test]
fn a_header_over_its_length_is_refused_before_it_is_looked_at() {
    for row in rows() {
        let long = vec![0xff; usize::try_from(row.most).unwrap() + 1];
        let (taken, answer) = taken_by(|| (row.again)(&long));
        assert_eq!(
            answer,
            Err(Bad::TooLong {
                bytes: row.most + 1,
                most: row.most
            }),
            "{}",
            row.name
        );
        assert_eq!(taken, 0, "{}", row.name);
    }
}

#[test]
fn one_spelling_only() {
    for row in rows() {
        let refused = |bytes: &[u8], what: &str| {
            let answer = (row.again)(bytes);
            assert!(
                answer.is_err(),
                "{}: {what} was read: {bytes:02x?}",
                row.name
            );
        };
        refused(&[&row.bytes[..], &[0]].concat(), "a byte after the end");
        refused(
            &[&[0xbf][..], &row.bytes[1..], &[0xff]].concat(),
            "a map without a length",
        );
        for start in starts(&row.bytes) {
            // The same number, written with more bytes than it needs.
            for (bytes, code) in [(1, 24), (2, 25), (4, 26), (8, 27)] {
                if start.next - start.at <= bytes {
                    let longer = [
                        &[start.kind << 5 | code][..],
                        &start.number.to_be_bytes()[8 - bytes..],
                    ]
                    .concat();
                    refused(
                        &[&row.bytes[..start.at], &longer, &row.bytes[start.next..]].concat(),
                        "a longer number",
                    );
                }
            }
        }
        if let [first, second, ..] = row.fields {
            let mut swapped = vec![0xa2];
            for field in [second, first] {
                head(NUMBER, field.key, &mut swapped);
                extreme(&field.kind, false, &mut swapped);
            }
            refused(&swapped, "keys that do not rise");
            let mut twice = vec![0xa2];
            for field in [first, first] {
                head(NUMBER, field.key, &mut twice);
                extreme(&field.kind, false, &mut twice);
            }
            refused(&twice, "a key that stands twice");
        }
    }
}

/// One million headers: random bytes, and good headers that were cut, changed in one byte, or put together out of two. None may end the program,
/// and what is read has to be written again byte for byte.
#[test]
fn random_bytes_never_panic_and_never_pass() {
    const SEED: u64 = 0x2026_1229;
    println!("seed {SEED:#x}");
    let (mut dice, rows) = (Dice(SEED), rows());
    let good = |fields, dice: &mut Dice| {
        let mut bytes = Vec::new();
        any_header(fields, dice, &mut bytes);
        bytes
    };
    for round in 0..1_000_000 {
        let row = &rows[dice.pick(rows.len())];
        match round % 4 {
            0 => {
                let bytes: Vec<u8> = (0..dice.within(0, 64))
                    .map(|_| dice.next().to_be_bytes()[0])
                    .collect();
                // Only a header without a field that has to be there can come out of random bytes.
                let answer = (row.again)(&bytes);
                let is_empty = bytes == [0xa0] && row.fields.is_empty();
                assert!(
                    is_empty || answer.is_err(),
                    "{}: random bytes passed: {bytes:02x?}",
                    row.name
                );
            }
            1 => {
                let bytes = good(row.fields, &mut dice);
                let end = dice.pick(bytes.len());
                assert!(
                    (row.again)(&bytes[..end]).is_err(),
                    "{}: cut at {end} of {bytes:02x?}",
                    row.name
                );
            }
            2 => {
                let mut bytes = good(row.fields, &mut dice);
                let at = dice.pick(bytes.len());
                bytes[at] ^= 1 << dice.pick(8);
                if let Ok(again) = (row.again)(&bytes) {
                    assert_eq!(again, bytes, "{}: two spellings of one header", row.name);
                }
            }
            _ => {
                let (one, other) = (
                    good(row.fields, &mut dice),
                    good(rows[dice.pick(rows.len())].fields, &mut dice),
                );
                let bytes = [
                    &one[..dice.pick(one.len())],
                    &other[dice.pick(other.len())..],
                ]
                .concat();
                if let Ok(again) = (row.again)(&bytes) {
                    assert_eq!(again, bytes, "{}: two spellings of one header", row.name);
                }
            }
        }
    }
}
