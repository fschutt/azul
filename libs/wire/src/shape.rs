//! What a header looks like, as data: its keys, the kind of each value and the limit of each value.
//!
//! The structs of this crate make their shape themselves (the macro `header!`), so there is one place where a field, its number and its
//! limit are written down. Three things read it: [`crate::scan`], which looks at a header before anything is copied out of it; the sizes
//! below, with which a reader refuses a length before it takes memory for it; and the tests, which compare it with `planning/tables.md`.

/// The deepest nesting of arrays and maps in a header, the header itself counted as 1. A test measures every shape.
pub const MAX_DEPTH: u8 = 4;

/// One field of a header.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    /// Its key in the map, from 1. The keys of one header rise.
    pub key: u64,
    pub name: &'static str,
    pub need: Need,
    pub kind: Kind,
}

/// Whether a field has to be there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    Must,
    /// It may be left out. There is no second way to say "not there": a `null` is refused.
    May,
}

/// What a value may be. The limits are part of it.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Number {
        least: u64,
        most: u64,
    },
    /// So many bytes and no others: an id, a hash.
    Exactly(u32),
    Bytes {
        least: u32,
        most: u32,
    },
    /// Text of so many bytes in UTF-8.
    Text {
        least: u32,
        most: u32,
    },
    /// One of these words, written as its number.
    Word(&'static [(u64, &'static str)]),
    /// An array: the number of the case, then its parts.
    Choice(&'static [Case]),
    /// An array of so many values of one kind.
    List {
        least: u32,
        most: u32,
        of: &'static Kind,
    },
    /// An array with exactly these values, such as the three numbers of a version.
    Row(&'static [Kind]),
    /// A map with keys of its own.
    Group(&'static [Field]),
}

/// One case of a [`Kind::Choice`].
#[derive(Clone, Copy, Debug)]
pub struct Case {
    pub number: u64,
    pub name: &'static str,
    pub parts: &'static [Part],
}

/// One value of a [`Case`].
#[derive(Clone, Copy, Debug)]
pub struct Part {
    pub name: &'static str,
    pub kind: Kind,
}

/// The bytes that a number takes as a head: 1 below 24, then 2, 3, 5 and 9.
const fn head_len(number: u64) -> u64 {
    if number < 24 {
        1
    } else if number <= 0xff {
        2
    } else if number <= 0xffff {
        3
    } else if number <= 0xffff_ffff {
        5
    } else {
        9
    }
}

/// The most bytes that a value of this kind can take.
#[must_use]
pub const fn most_bytes(kind: &Kind) -> u64 {
    match kind {
        Kind::Number { most, .. } => head_len(*most),
        Kind::Exactly(count) => head_len(*count as u64) + *count as u64,
        Kind::Bytes { most, .. } | Kind::Text { most, .. } => head_len(*most as u64) + *most as u64,
        Kind::Word(words) => {
            let (mut at, mut most) = (0, 0);
            while at < words.len() {
                most = larger(most, head_len(words[at].0));
                at += 1;
            }
            most
        }
        Kind::Choice(cases) => {
            let (mut at, mut most) = (0, 0);
            while at < cases.len() {
                let case = &cases[at];
                let mut bytes = head_len(case.parts.len() as u64 + 1) + head_len(case.number);
                let mut part = 0;
                while part < case.parts.len() {
                    bytes += most_bytes(&case.parts[part].kind);
                    part += 1;
                }
                most = larger(most, bytes);
                at += 1;
            }
            most
        }
        Kind::List { most, of, .. } => head_len(*most as u64) + *most as u64 * most_bytes(of),
        Kind::Row(kinds) => {
            let (mut at, mut bytes) = (0, head_len(kinds.len() as u64));
            while at < kinds.len() {
                bytes += most_bytes(&kinds[at]);
                at += 1;
            }
            bytes
        }
        Kind::Group(fields) => most_of(fields),
    }
}

/// The most bytes that a header with these fields can take.
#[must_use]
pub const fn most_of(fields: &[Field]) -> u64 {
    let (mut at, mut bytes) = (0, head_len(fields.len() as u64));
    while at < fields.len() {
        bytes += head_len(fields[at].key) + most_bytes(&fields[at].kind);
        at += 1;
    }
    bytes
}

/// The most values that a value of this kind can hold, itself counted.
#[must_use]
pub const fn most_items(kind: &Kind) -> u64 {
    match kind {
        Kind::Number { .. }
        | Kind::Exactly(_)
        | Kind::Bytes { .. }
        | Kind::Text { .. }
        | Kind::Word(_) => 1,
        Kind::Choice(cases) => {
            let (mut at, mut most) = (0, 0);
            while at < cases.len() {
                let (mut part, mut items) = (0, 2);
                while part < cases[at].parts.len() {
                    items += most_items(&cases[at].parts[part].kind);
                    part += 1;
                }
                most = larger(most, items);
                at += 1;
            }
            most
        }
        Kind::List { most, of, .. } => 1 + *most as u64 * most_items(of),
        Kind::Row(kinds) => {
            let (mut at, mut items) = (0, 1);
            while at < kinds.len() {
                items += most_items(&kinds[at]);
                at += 1;
            }
            items
        }
        Kind::Group(fields) => most_items_of(fields),
    }
}

/// The most values that a header with these fields can hold: itself, the keys and what stands under them.
#[must_use]
pub const fn most_items_of(fields: &[Field]) -> u64 {
    let (mut at, mut items) = (0, 1);
    while at < fields.len() {
        items += 1 + most_items(&fields[at].kind);
        at += 1;
    }
    items
}

/// The arrays and maps inside each other in a value of this kind.
#[must_use]
pub const fn depth(kind: &Kind) -> u8 {
    match kind {
        Kind::Number { .. }
        | Kind::Exactly(_)
        | Kind::Bytes { .. }
        | Kind::Text { .. }
        | Kind::Word(_) => 0,
        Kind::Choice(cases) => {
            let (mut at, mut deepest) = (0, 0);
            while at < cases.len() {
                let mut part = 0;
                while part < cases[at].parts.len() {
                    deepest = deeper(deepest, depth(&cases[at].parts[part].kind));
                    part += 1;
                }
                at += 1;
            }
            deepest + 1
        }
        Kind::List { of, .. } => depth(of) + 1,
        Kind::Row(kinds) => {
            let (mut at, mut deepest) = (0, 0);
            while at < kinds.len() {
                deepest = deeper(deepest, depth(&kinds[at]));
                at += 1;
            }
            deepest + 1
        }
        Kind::Group(fields) => depth_of(fields),
    }
}

/// The arrays and maps inside each other in a header with these fields.
#[must_use]
pub const fn depth_of(fields: &[Field]) -> u8 {
    let (mut at, mut deepest) = (0, 0);
    while at < fields.len() {
        deepest = deeper(deepest, depth(&fields[at].kind));
        at += 1;
    }
    deepest + 1
}

const fn larger(one: u64, two: u64) -> u64 {
    if one > two {
        one
    } else {
        two
    }
}

const fn deeper(one: u8, two: u8) -> u8 {
    if one > two {
        one
    } else {
        two
    }
}
