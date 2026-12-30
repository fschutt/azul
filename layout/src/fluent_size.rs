//! How large a file of translations is once it is parsed, asked before it is parsed.
//!
//! A pack of translations may come from a stranger. The parser calls itself for each `{` inside
//! a `{` and each `(` inside a `(`, so ten thousand of them on one line end the program; four
//! bytes (`a=b` and the end of the line) become some hundred bytes of parsed message; and the
//! names in one call are compared each with each.

use alloc::vec::Vec;
use core::fmt;

/// The most parts of one file: a line, and each `{`, `(`, `[`, `,` and `:` in it. Our largest
/// file, the 5,944 lines of AzWorkspace, is a tenth of it.
pub(super) const MAX_PARTS: usize = 100_000;
/// The most parts of all files of a pack.
pub(super) const MAX_PACK_PARTS: usize = 2 * MAX_PARTS;
/// How deep placeables and calls lie inside each other in one message.
const MAX_DEPTH: usize = 32;
/// The most named arguments of one call (`NUMBER($n, minimumFractionDigits: 2)`).
const MAX_NAMES: usize = 256;

/// What a file of translations comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Size {
    /// It can be parsed, and has so many parts.
    Parts(usize),
    /// It is not parsed.
    Over(Over),
}

/// Which limit a file of translations is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Over {
    Parts,
    Depth,
    Names,
}

impl fmt::Display for Over {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parts => write!(f, "more than {MAX_PARTS} lines and placeables"),
            Self::Depth => write!(f, "more than {MAX_DEPTH} placeables inside each other"),
            Self::Names => write!(f, "more than {MAX_NAMES} named arguments in one call"),
        }
    }
}

/// What the parser is inside of. Outside of all of them is the text of a message.
#[derive(Clone, Copy)]
enum Inside {
    /// `{ ... }` before its `->`: a string has quotes here.
    Placeable,
    /// The variants after `{ $n ->`: text, in which only braces mean something.
    Variants,
    /// `NAME( ... )`, with so many named arguments until now.
    Call { names: usize },
}

/// Measures `source` as the parser reads it.
///
/// Every line that begins a message or a term (`name = `) begins outside of all braces: at no
/// place inside a placeable does the parser accept a name with a `=` after it, it gives the
/// message up there and goes on with the next one.
pub(super) fn size_of(source: &str) -> Size {
    let mut parts = 0_usize;
    let mut inside: Vec<Inside> = Vec::new();
    for line in source.as_bytes().split(|b| *b == b'\n') {
        parts += 1;
        if line.first() == Some(&b'#') {
            inside.clear();
            continue;
        }
        if begins_a_message(line) {
            inside.clear();
        }
        match measure_line(line, &mut inside) {
            Ok(of_the_line) => parts += of_the_line,
            Err(over) => return Size::Over(over),
        }
        if parts > MAX_PARTS {
            return Size::Over(Over::Parts);
        }
    }
    Size::Parts(parts)
}

/// The parts in one line; `inside` is where the line begins, and then where it ends.
fn measure_line(line: &[u8], inside: &mut Vec<Inside>) -> Result<usize, Over> {
    let mut parts = 0;
    let mut bytes = line.iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        if matches!(byte, b'{' | b'(' | b'[' | b',' | b':') {
            parts += 1;
        }
        let text = matches!(inside.last(), None | Some(Inside::Variants));
        match byte {
            b'{' => inside.push(Inside::Placeable),
            // A brace of a text that is closed: it ends the placeable, or it is a mistake.
            b'}' => {
                inside.pop();
            }
            b'"' if !text => {
                // A string ends at its quote, at the latest with the line.
                while let Some(in_string) = bytes.next() {
                    match in_string {
                        b'"' => break,
                        // The letter after it is part of the string, a quote too.
                        b'\\' => {
                            bytes.next();
                        }
                        _ => {}
                    }
                }
            }
            b'(' if !text => inside.push(Inside::Call { names: 0 }),
            b')' if matches!(inside.last(), Some(Inside::Call { .. })) => {
                inside.truncate(inside.len() - 1);
            }
            b':' => {
                if let Some(Inside::Call { names }) = inside.last_mut() {
                    *names += 1;
                    if *names > MAX_NAMES {
                        return Err(Over::Names);
                    }
                }
            }
            b'-' if bytes.peek() == Some(&b'>') => {
                if let Some(place) = inside.last_mut() {
                    if matches!(place, Inside::Placeable) {
                        *place = Inside::Variants;
                    }
                }
            }
            _ => {}
        }
        if inside.len() > MAX_DEPTH {
            return Err(Over::Depth);
        }
    }
    Ok(parts)
}

/// Whether a line begins a message (`name = `) or a term (`-name = `).
fn begins_a_message(line: &[u8]) -> bool {
    let name = line.strip_prefix(b"-").unwrap_or(line);
    if !name.first().is_some_and(u8::is_ascii_alphabetic) {
        return false;
    }
    let after = name
        .iter()
        .position(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
        .map_or(&[][..], |end| &name[end..]);
    after.iter().find(|b| **b != b' ') == Some(&b'=')
}

#[cfg(test)]
#[path = "fluent_size_test.rs"]
mod tests;
