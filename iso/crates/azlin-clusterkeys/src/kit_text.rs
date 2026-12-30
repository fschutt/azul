//! The recovery kit as text: one line for each part, made so that a person can type it back from paper and is told which line is wrong.
//!
//! ```text
//! azlin-recovery-kit-1
//! cluster: eu1 =5b1c02
//! made: 2026-12-30 =9f0e41
//! root: 0G2K-...-7YMR =c3a81d
//! ...
//! all: =8d1f02c6a97be3305514cc08
//! ```
//!
//! After the `=` of a line come six digits made from its name and its value: they find the line with the typing error. The last line has
//! 24 digits made from everything above it: a line that is missing, or comes from another sheet, does not pass.
//!
//! A secret of 32 bytes is written like a recovery code of the apps, so `o` counts as `0` and `l` as `1`. Every other value keeps its
//! letters as they are; a space or a letter outside ASCII is written as `%` and two digits. A long value may go over several rows.

use azlin_proto::hex;
use azul_crypto::hash::sha384_parts;
use azul_crypto::recovery_code::{code_from_text, code_to_text};
use zeroize::Zeroizing;

use crate::kit::{KitError, Part};

/// The first word, with the version of the form.
pub(crate) const HEAD: &str = "azlin-recovery-kit-1";
/// What the first word of every version begins with.
const ANY_HEAD: &str = "azlin-recovery-kit-";

/// The longest text that is read or made. A kit without certificates is about 700 bytes.
pub(crate) const TEXT_MAX: usize = 12 * 1024;

const LINE_DIGITS: usize = 6;
const ALL_DIGITS: usize = 24;

/// The parts and their values, in the order of the sheet.
pub(crate) type Lines = Vec<(Part, Zeroizing<String>)>;

/// How the value of a part is written.
enum Form {
    /// 32 secret bytes, in groups of four letters and digits.
    Code,
    /// A text, letter for letter.
    Letters,
}

const fn form(part: Part) -> Form {
    match part {
        Part::Root | Part::NextMapKey | Part::Approver | Part::CopySeal | Part::Export => {
            Form::Code
        }
        Part::Cluster
        | Part::Made
        | Part::CopyUrl
        | Part::CopyUser
        | Part::CopyPassword
        | Part::CopyRoots
        | Part::ExportOlder => Form::Letters,
    }
}

fn digits(label: &str, parts: &[&[u8]], count: usize) -> String {
    let mut all: Vec<&[u8]> = vec![label.as_bytes(), &[0]];
    all.extend_from_slice(parts);
    let mut text = hex(&sha384_parts(&all));
    text.truncate(count);
    text
}

fn line_digits(part: Part, value: &str) -> String {
    let parts = [part.name().as_bytes(), &[0], value.as_bytes()];
    digits("azlin-kit-line-1", &parts, LINE_DIGITS)
}

fn all_digits(above: &str) -> String {
    digits("azlin-kit-all-1", &[above.as_bytes()], ALL_DIGITS)
}

/// The text of `lines`, whose values are written already ([`code`], [`letters`]).
pub(crate) fn write(lines: &Lines) -> Zeroizing<String> {
    let size: usize = lines.iter().map(|(_, value)| value.len() + 40).sum();
    // room for all of it at once: a text that grows leaves its older, shorter self behind in memory
    let mut out = Zeroizing::new(String::with_capacity(size + 100));
    out.push_str(HEAD);
    out.push('\n');
    for (part, value) in lines {
        out.push_str(part.name());
        out.push_str(": ");
        out.push_str(value);
        out.push_str(" =");
        out.push_str(&line_digits(*part, value));
        out.push('\n');
    }
    let all = all_digits(&out);
    out.push_str("all: =");
    out.push_str(&all);
    out.push('\n');
    out
}

/// The digits of the last line, which are different for every kit.
pub(crate) fn mark(text: &str) -> Option<&str> {
    text.trim_end().rsplit_once("all: =").map(|(_, all)| all)
}

struct Entry<'a> {
    name: &'a str,
    /// The words of the value, and its digits as the last word.
    words: Vec<&'a str>,
}

/// Whether `word` is the first word of a kit, of this version or another one.
fn is_a_head(word: &str) -> bool {
    word.get(..ANY_HEAD.len())
        .is_some_and(|begin| begin.eq_ignore_ascii_case(ANY_HEAD))
}

/// The entries of `text`: a word such as `root:` begins one, and what follows belongs to it.
fn entries(text: &str) -> Result<Vec<Entry<'_>>, KitError> {
    if text.len() > TEXT_MAX {
        return Err(KitError::TooLong);
    }
    let mut words = text.split_whitespace();
    let head = words.next().unwrap_or_default();
    if !head.eq_ignore_ascii_case(HEAD) {
        return Err(if is_a_head(head) {
            KitError::OtherVersion
        } else {
            KitError::NotAKit
        });
    }
    let mut out: Vec<Entry<'_>> = Vec::new();
    for word in words {
        let begins = word
            .strip_suffix(':')
            .filter(|name| name.eq_ignore_ascii_case("all") || Part::named(name).is_some());
        match (begins, out.last_mut()) {
            (Some(name), _) => out.push(Entry {
                name,
                words: Vec::new(),
            }),
            (None, Some(entry)) => entry.words.push(word),
            (None, None) => return Err(KitError::NotAKit),
        }
    }
    Ok(out)
}

/// The lines of a text that a person typed or a camera read, each checked against its digits, and all of them against the last line.
///
/// # Errors
/// Which line is wrong, is there twice, or that one is missing. No error repeats what was typed.
pub(crate) fn read(text: &str) -> Result<Lines, KitError> {
    let mut lines: Lines = Vec::new();
    let mut entries = entries(text)?.into_iter();
    let last = entries.next_back().ok_or(KitError::NotWhole)?;
    for entry in entries {
        // `all:` in the middle: two sheets, one after the other
        let part = Part::named(entry.name).ok_or(KitError::NotWhole)?;
        if lines.iter().any(|(before, _)| *before == part) {
            return Err(KitError::Twice(part));
        }
        lines.push((part, value_of(part, &entry.words)?));
    }
    let [all] = last.words.as_slice() else {
        return Err(KitError::NotWhole);
    };
    let written = write(&lines);
    let right = mark(&written).is_some_and(|mark| {
        last.name.eq_ignore_ascii_case("all")
            && all
                .strip_prefix('=')
                .is_some_and(|all| all.eq_ignore_ascii_case(mark))
    });
    if right {
        Ok(lines)
    } else {
        Err(KitError::NotWhole)
    }
}

/// What one line of the sheet is, when somebody types it in by itself.
pub(crate) enum Line {
    /// It says no part.
    Empty,
    /// The first one.
    Head,
    Of(Part),
    /// The last one, with the digits over all the others.
    All,
}

/// Reads one line and holds it against its own digits. A value stands in one line here, however long it is.
///
/// # Errors
/// It begins with none of the words of the sheet, or has a typing error. No error repeats what was typed.
pub(crate) fn line(text: &str) -> Result<Line, KitError> {
    let mut words = text.split_whitespace();
    let Some(first) = words.next() else {
        return Ok(Line::Empty);
    };
    if first.eq_ignore_ascii_case(HEAD) {
        return Ok(Line::Head);
    }
    if is_a_head(first) {
        return Err(KitError::OtherVersion);
    }
    let name = first.strip_suffix(':').ok_or(KitError::UnknownLine)?;
    if name.eq_ignore_ascii_case("all") {
        return Ok(Line::All);
    }
    let part = Part::named(name).ok_or(KitError::UnknownLine)?;
    value_of(part, &words.collect::<Vec<_>>())?;
    Ok(Line::Of(part))
}

fn value_of(part: Part, words: &[&str]) -> Result<Zeroizing<String>, KitError> {
    let mistyped = || KitError::Mistyped(part);
    let (digits, value) = words.split_last().ok_or_else(mistyped)?;
    let digits = digits.strip_prefix('=').ok_or_else(mistyped)?;
    let value = Zeroizing::new(value.concat());
    let value = match form(part) {
        Form::Code => code(code_from_text(&value).map_err(|_| mistyped())?.expose()),
        Form::Letters => {
            let read = plain(&value).ok_or_else(mistyped)?;
            // one text has one spelling: `%41` for `A` is not how this program writes it
            if *letters(&read) != *value {
                return Err(mistyped());
            }
            value
        }
    };
    if line_digits(part, &value).eq_ignore_ascii_case(digits) {
        Ok(value)
    } else {
        Err(mistyped())
    }
}

/// 32 secret bytes as they stand on the sheet.
pub(crate) fn code(secret: &[u8; 32]) -> Zeroizing<String> {
    code_to_text(secret)
}

/// A text as it stands on the sheet: every visible ASCII letter as it is, everything else as `%` and two digits. A `:` at the end is
/// written so too, because a word with it would begin a new line.
pub(crate) fn letters(text: &str) -> Zeroizing<String> {
    let last = text.len().saturating_sub(1);
    let mut out = Zeroizing::new(String::with_capacity(text.len() * 3));
    for (at, byte) in text.bytes().enumerate() {
        if byte.is_ascii_graphic() && byte != b'%' && !(byte == b':' && at == last) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push_str(&hex(&[byte]));
        }
    }
    out
}

/// The text that [`letters`] wrote.
pub(crate) fn plain(written: &str) -> Option<Zeroizing<String>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(written.len()));
    let mut rest = written.bytes();
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let (high, low) = (digit(rest.next()?)?, digit(rest.next()?)?);
            bytes.push((high << 4) | low);
        } else {
            bytes.push(byte);
        }
    }
    std::str::from_utf8(&bytes)
        .ok()
        .map(|text| Zeroizing::new(text.to_string()))
}

const fn digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}
