//! CBOR by hand: headers that the shapes allow, and the places where a value begins.

use azlin_wire::{
    limits::SIGNATURES_MOST,
    shape::{Field, Kind},
};

pub const NUMBER: u8 = 0;
pub const BYTES: u8 = 2;
pub const TEXT: u8 = 3;
pub const ARRAY: u8 = 4;
pub const MAP: u8 = 5;

/// SplitMix64: small, and the same numbers on every machine.
pub struct Dice(pub u64);

impl Dice {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    /// A number from `least` to `most`. The two ends come often: most faults sit there.
    pub fn within(&mut self, least: u64, most: u64) -> u64 {
        match self.next() % 8 {
            0 => least,
            1 => most,
            _ => match (most - least).checked_add(1) {
                Some(count) => least + self.next() % count,
                None => self.next(),
            },
        }
    }

    pub fn pick(&mut self, count: usize) -> usize {
        usize::try_from(self.next() % count as u64).unwrap()
    }
}

/// The start of a value in the shortest form.
pub fn head(kind: u8, number: u64, out: &mut Vec<u8>) {
    let kind = kind << 5;
    let bytes = number.to_be_bytes();
    match number {
        0..=23 => out.push(kind | bytes[7]),
        24..=0xff => out.extend([kind | 24, bytes[7]]),
        0x100..=0xffff => {
            out.push(kind | 25);
            out.extend(&bytes[6..]);
        }
        0x1_0000..=0xffff_ffff => {
            out.push(kind | 26);
            out.extend(&bytes[4..]);
        }
        _ => {
            out.push(kind | 27);
            out.extend(bytes);
        }
    }
}

/// The start of one value inside a header.
#[derive(Clone, Copy, Debug)]
pub struct Start {
    pub at: usize,
    /// Where its content begins.
    pub next: usize,
    pub kind: u8,
    pub number: u64,
}

/// Every value of a header in the order in which it is written. The header has to be a good one.
pub fn starts(bytes: &[u8]) -> Vec<Start> {
    let (mut found, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        let extra = match bytes[at] & 0x1f {
            small @ 0..=23 => (u64::from(small), 0),
            long => {
                let count = 1 << (long - 24);
                (
                    bytes[at + 1..at + 1 + count]
                        .iter()
                        .fold(0, |number, byte| number << 8 | u64::from(*byte)),
                    count,
                )
            }
        };
        let start = Start {
            at,
            next: at + 1 + extra.1,
            kind: bytes[at] >> 5,
            number: extra.0,
        };
        found.push(start);
        at = start.next;
        if start.kind == BYTES || start.kind == TEXT {
            at += usize::try_from(start.number).unwrap();
        }
    }
    found
}

/// Letters behind a `0`. Without the digit, twelve letters are the id of a link and no readable name for one.
fn some_text(length: u64, dice: &mut Dice) -> Vec<u8> {
    (0..length)
        .map(|at| match at {
            0 => b'0',
            _ => b'a' + u8::try_from(dice.next() % 26).unwrap(),
        })
        .collect()
}

/// A set of two signatures in the form of suite 3, 4,765 bytes long. No key verifies it. Whoever reads such a field looks whether both signatures are
/// there, so random bytes would be refused.
pub fn signature_set(one: u8) -> Vec<u8> {
    let key = [one; 16];
    // Version 1 of the form, then the suite.
    let mut set = b"AZX\x02\x01\x00\x03".to_vec();
    set.extend(key);
    // No flags, two signatures.
    set.extend([0, 0, 2]);
    // Ed25519 is 1, ML-DSA-87 is 3, both in their first version.
    for (algorithm, length) in [(1, 64_u32), (3, 4627)] {
        set.extend([0, algorithm, 0, 1]);
        set.extend(key);
        set.extend(length.to_be_bytes());
        set.resize(set.len() + length as usize, one);
    }
    set
}

/// Some value of this kind.
pub fn any(kind: &Kind, dice: &mut Dice, out: &mut Vec<u8>) {
    match kind {
        Kind::Number { least, most } => head(NUMBER, dice.within(*least, *most), out),
        Kind::Exactly(count) => {
            head(BYTES, u64::from(*count), out);
            out.extend((0..*count).map(|_| dice.next().to_be_bytes()[0]));
        }
        Kind::Bytes {
            most: SIGNATURES_MOST,
            ..
        } => {
            let set = signature_set(dice.next().to_be_bytes()[0]);
            head(BYTES, set.len() as u64, out);
            out.extend(set);
        }
        Kind::Bytes { least, most } => {
            // Mostly short ones, so that a million headers take seconds.
            let more = if dice.next() % 8 == 0 { 300 } else { 30 };
            let length = dice.within(u64::from(*least), u64::from((*most).min(least + more)));
            head(BYTES, length, out);
            out.extend((0..length).map(|_| dice.next().to_be_bytes()[0]));
        }
        Kind::Text { least, most } => {
            let length = dice.within(u64::from(*least), u64::from(*most));
            head(TEXT, length, out);
            out.extend(some_text(length, dice));
        }
        Kind::Word(words) => head(NUMBER, words[dice.pick(words.len())].0, out),
        Kind::Choice(cases) => {
            let case = &cases[dice.pick(cases.len())];
            head(ARRAY, case.parts.len() as u64 + 1, out);
            head(NUMBER, case.number, out);
            for part in case.parts {
                any(&part.kind, dice, out);
            }
        }
        Kind::List { least, most, of } => {
            let more = if dice.next() % 8 == 0 { 20 } else { 2 };
            let count = dice.within(u64::from(*least), u64::from((*most).min(least + more)));
            let mut values: Vec<Vec<u8>> = (0..count)
                .map(|_| {
                    let mut value = Vec::new();
                    any(of, dice, &mut value);
                    value
                })
                .collect();
            if let Kind::Text { .. } = of {
                // The one list of words, the features, is in order. Without the length in front of them.
                values.sort_by(|one, other| {
                    one[starts(one)[0].next..].cmp(&other[starts(other)[0].next..])
                });
                values.dedup();
            }
            head(ARRAY, values.len() as u64, out);
            out.extend(values.concat());
        }
        Kind::Row(kinds) => {
            head(ARRAY, kinds.len() as u64, out);
            for kind in *kinds {
                any(kind, dice, out);
            }
        }
        Kind::Group(fields) => any_header(fields, dice, out),
    }
}

/// Some header with these fields. A field that may be left out is there every second time.
pub fn any_header(fields: &[Field], dice: &mut Dice, out: &mut Vec<u8>) {
    let there: Vec<&Field> = fields
        .iter()
        .filter(|field| field.need == azlin_wire::shape::Need::Must || dice.next() % 2 == 0)
        .collect();
    head(MAP, there.len() as u64, out);
    for field in there {
        head(NUMBER, field.key, out);
        any(&field.kind, dice, out);
    }
}

/// The smallest value of this kind, or the longest.
pub fn extreme(kind: &Kind, longest: bool, out: &mut Vec<u8>) {
    let of = |least: u32, most: u32| u64::from(if longest { most } else { least });
    match kind {
        Kind::Number { least, most } => head(NUMBER, if longest { *most } else { *least }, out),
        Kind::Exactly(count) => {
            head(BYTES, u64::from(*count), out);
            out.extend((0..*count).map(|_| 7));
        }
        Kind::Bytes { least, most } => {
            head(BYTES, of(*least, *most), out);
            out.extend((0..of(*least, *most)).map(|_| 7));
        }
        Kind::Text { least, most } => {
            head(TEXT, of(*least, *most), out);
            out.extend((0..of(*least, *most)).map(|_| b'a'));
        }
        Kind::Word(words) => head(
            NUMBER,
            if longest {
                words[words.len() - 1].0
            } else {
                words[0].0
            },
            out,
        ),
        Kind::Choice(cases) => {
            let written = cases.iter().map(|case| {
                let mut written = Vec::new();
                head(ARRAY, case.parts.len() as u64 + 1, &mut written);
                head(NUMBER, case.number, &mut written);
                for part in case.parts {
                    extreme(&part.kind, longest, &mut written);
                }
                written
            });
            let chosen = if longest {
                written.max_by_key(Vec::len)
            } else {
                written.min_by_key(Vec::len)
            };
            out.extend(chosen.unwrap());
        }
        Kind::List {
            least,
            most,
            of: inner,
        } => {
            head(ARRAY, of(*least, *most), out);
            for _ in 0..of(*least, *most) {
                extreme(inner, longest, out);
            }
        }
        Kind::Row(kinds) => {
            head(ARRAY, kinds.len() as u64, out);
            for kind in *kinds {
                extreme(kind, longest, out);
            }
        }
        Kind::Group(fields) => extreme_header(fields, longest, out),
    }
}

/// A header with all of these fields.
pub fn extreme_header(fields: &[Field], longest: bool, out: &mut Vec<u8>) {
    head(MAP, fields.len() as u64, out);
    for field in fields {
        head(NUMBER, field.key, out);
        extreme(&field.kind, longest, out);
    }
}
