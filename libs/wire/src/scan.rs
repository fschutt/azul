//! The first look at a header: does it have the shape that the verb asks for? Nothing is copied and no memory is taken here.
//!
//! Example: an `object_delete` whose list says "4 billion names" is refused at the number, and a `pack_put` with a key that nobody knows is refused at
//! the key. [`azlin_cbor`] reads the header afterwards, so what it takes memory for was allowed by this look.
//!
//! The rules of the one spelling (the shortest numbers, keys that rise, nothing after the end) are checked here as far as the look goes past
//! them, and once more by `azlin_cbor` and by the comparison at the end of [`crate::head::Header::decode`].

use crate::{
    bad::Bad,
    shape::{Case, Field, Kind, Need},
};

/// The name of a header that is no map at all.
const WHOLE: &str = "header";

const NUMBER: u8 = 0;
const BYTES: u8 = 2;
const TEXT: u8 = 3;
const ARRAY: u8 = 4;
const MAP: u8 = 5;

/// Whether `bytes` have the shape of `fields`.
///
/// # Errors
///
/// The first thing that does not fit.
pub fn check(bytes: &[u8], fields: &[Field]) -> Result<(), Bad> {
    let mut rest = Rest(bytes);
    group(&mut rest, fields, WHOLE)?;
    if rest.0.is_empty() {
        Ok(())
    } else {
        Err(Bad::MoreBytes)
    }
}

struct Rest<'a>(&'a [u8]);

impl Rest<'_> {
    fn skip(&mut self, count: u64) -> Result<(), Bad> {
        let count = usize::try_from(count).map_err(|_| Bad::CutOff)?;
        self.0 = self.0.get(count..).ok_or(Bad::CutOff)?;
        Ok(())
    }

    fn number_of<const N: usize>(&mut self) -> Result<u64, Bad> {
        let (bytes, rest) = self.0.split_first_chunk::<N>().ok_or(Bad::CutOff)?;
        self.0 = rest;
        Ok(bytes
            .iter()
            .fold(0, |number, byte| number << 8 | u64::from(*byte)))
    }

    /// The kind and the number at the start of a value.
    fn head(&mut self) -> Result<(u8, u64), Bad> {
        let (first, rest) = self.0.split_first().ok_or(Bad::CutOff)?;
        self.0 = rest;
        let (number, shortest) = match first & 0x1f {
            small @ 0..=23 => (u64::from(small), true),
            24 => self.number_of::<1>().map(|number| (number, number >= 24))?,
            25 => self
                .number_of::<2>()
                .map(|number| (number, number > 0xff))?,
            26 => self
                .number_of::<4>()
                .map(|number| (number, number > 0xffff))?,
            27 => self
                .number_of::<8>()
                .map(|number| (number, number > 0xffff_ffff))?,
            _ => return Err(Bad::Spelling),
        };
        if shortest {
            Ok((first >> 5, number))
        } else {
            Err(Bad::Spelling)
        }
    }

    /// The number at the start of a value that has to be of the kind `wanted`.
    fn head_of(&mut self, wanted: u8, field: &'static str) -> Result<u64, Bad> {
        match self.head()? {
            (kind, number) if kind == wanted => Ok(number),
            _ => Err(Bad::OtherKind { field }),
        }
    }
}

fn within(number: u64, least: u64, most: u64, field: &'static str) -> Result<u64, Bad> {
    if (least..=most).contains(&number) {
        Ok(number)
    } else {
        Err(Bad::OverLimit { field })
    }
}

fn group(rest: &mut Rest<'_>, fields: &[Field], field: &'static str) -> Result<(), Bad> {
    let count = rest.head_of(MAP, field)?;
    let mut open = fields.iter();
    let mut last = 0;
    for _ in 0..count {
        let key = rest.head_of(NUMBER, field)?;
        if key != 0 && key <= last {
            return Err(Bad::Spelling);
        }
        last = key;
        // Each key ends the loop or takes a field away, so a count that is too large ends at the first key too many.
        let known = loop {
            match open.next() {
                Some(one) if one.key == key => break one,
                Some(one) if one.key < key && one.need == Need::May => {}
                Some(one) if one.key < key => return Err(Bad::Missing { field: one.name }),
                _ => return Err(Bad::UnknownKey { key }),
            }
        };
        value(rest, &known.kind, known.name)?;
    }
    match open.find(|one| one.need == Need::Must) {
        Some(one) => Err(Bad::Missing { field: one.name }),
        None => Ok(()),
    }
}

/// The depth of the shape bounds this recursion, not the header: a header cannot nest where the shape does not.
fn value(rest: &mut Rest<'_>, kind: &Kind, field: &'static str) -> Result<(), Bad> {
    match kind {
        Kind::Number { least, most } => {
            let number = rest.head_of(NUMBER, field)?;
            within(number, *least, *most, field).map(|_| ())
        }
        Kind::Exactly(count) => {
            let length = rest.head_of(BYTES, field)?;
            within(length, u64::from(*count), u64::from(*count), field)?;
            rest.skip(length)
        }
        Kind::Bytes { least, most } => {
            let length = rest.head_of(BYTES, field)?;
            within(length, u64::from(*least), u64::from(*most), field)?;
            rest.skip(length)
        }
        Kind::Text { least, most } => {
            let length = rest.head_of(TEXT, field)?;
            within(length, u64::from(*least), u64::from(*most), field)?;
            rest.skip(length)
        }
        Kind::Word(words) => {
            let number = rest.head_of(NUMBER, field)?;
            if words.iter().any(|(word, _)| *word == number) {
                Ok(())
            } else {
                Err(Bad::UnknownWord { field })
            }
        }
        Kind::Choice(cases) => choice(rest, cases, field),
        Kind::List { least, most, of } => {
            let count = rest.head_of(ARRAY, field)?;
            within(count, u64::from(*least), u64::from(*most), field)?;
            for _ in 0..count {
                value(rest, of, field)?;
            }
            Ok(())
        }
        Kind::Row(kinds) => {
            if rest.head_of(ARRAY, field)? != kinds.len() as u64 {
                return Err(Bad::OtherKind { field });
            }
            for kind in *kinds {
                value(rest, kind, field)?;
            }
            Ok(())
        }
        Kind::Group(fields) => group(rest, fields, field),
    }
}

fn choice(rest: &mut Rest<'_>, cases: &[Case], field: &'static str) -> Result<(), Bad> {
    let count = rest.head_of(ARRAY, field)?;
    if count == 0 {
        return Err(Bad::OtherKind { field });
    }
    let number = rest.head_of(NUMBER, field)?;
    let case = cases
        .iter()
        .find(|case| case.number == number)
        .ok_or(Bad::UnknownWord { field })?;
    if count != case.parts.len() as u64 + 1 {
        return Err(Bad::OtherKind { field });
    }
    for part in case.parts {
        value(rest, &part.kind, part.name)?;
    }
    Ok(())
}
