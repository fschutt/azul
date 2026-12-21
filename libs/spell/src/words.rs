//! The words of a text, and what is no word: numbers, addresses, file names, code, words in capitals.
//!
//! A word is a run of letters, with apostrophes and hyphens inside it (`don't`, `E-Mail-Adresse`). A piece of text without a space is
//! looked at as a whole first: an address or a line of code has no words at all. Only Latin letters are words here.

use std::{borrow::Cow, ops::Range};

use unicode_normalization::{is_nfc, UnicodeNormalization};

use crate::limits;

/// `text` with composed letters (`u` and two dots are `ü`).
pub(crate) fn nfc(text: &str) -> Cow<'_, str> {
    if text.is_ascii() || is_nfc(text) {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.nfc().collect())
    }
}

/// What a person may choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WordOptions {
    /// Words in capitals are checked too. Off: `AZWRITER` and `GMBH` are left alone.
    pub capitals: bool,
}

/// A word of a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word<'a> {
    pub text: &'a str,
    /// Its bytes in the text.
    pub range: Range<usize>,
    /// A hyphen stands before it (`-sträucher`), behind it (`Haus-`): the other half of the word is left out.
    pub hyphen_before: bool,
    pub hyphen_after: bool,
    /// A full stop follows: it may be an abbreviation (`usw.`).
    pub dot_after: bool,
}

/// The last part of a name with a dot in it that makes it an address or a file and not two words without a space between them. No
/// ending that is a word of its own (`at`, `so`, `it`, `me`).
static ENDINGS: [&str; 62] = [
    "com", "org", "net", "de", "eu", "io", "uk", "edu", "gov", "info", "app", "dev", "cloud", "html", "htm", "php", "pdf", "doc",
    "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "txt", "md", "png", "jpg", "jpeg", "gif", "svg", "webp", "heic",
    "mp3", "mp4", "mov", "wav", "ogg", "zip", "gz", "tar", "json", "toml", "yaml", "yml", "xml", "csv", "sql", "exe", "dll", "dmg", "apk",
    "rs", "py", "js", "ts", "css", "sh", "ini",
];

fn is_hyphen(c: char) -> bool {
    matches!(c, '-' | '\u{2010}' | '\u{2011}')
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '’')
}

/// Marks that belong to the letter before them, and characters nobody sees inside a word.
fn is_silent(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{ad}' | '\u{200b}'..='\u{200d}' | '\u{2060}')
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || is_silent(c)
}

fn is_latin(c: char) -> bool {
    matches!(u32::from(c), 0..=0x24f | 0x1e00..=0x1eff | 0xfb00..=0xfb06) || is_silent(c)
}

/// Whether a piece of text without a space is an address, a path, a file name or a tag.
fn is_address(piece: &str) -> bool {
    let has_prefix = |p: &str| piece.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p));
    if piece.contains("://") || piece.contains('@') || has_prefix("www.") || has_prefix("mailto:") {
        return true;
    }
    if piece.starts_with('#') && piece.len() > 1 {
        return true;
    }
    if piece.starts_with(['/', '~']) || piece.starts_with("./") || piece.starts_with("../") || piece.matches('/').count() > 1 {
        return true;
    }
    let host = piece.split(['/', '?', ':']).next().unwrap_or_default();
    host.rsplit_once('.').is_some_and(|(head, end)| {
        head.chars().next_back().is_some_and(char::is_alphanumeric) && ENDINGS.contains(&end.to_ascii_lowercase().as_str())
    })
}

/// Whether a piece of text without a space is code.
fn is_code(piece: &str) -> bool {
    // _so_ and *so* are written for emphasis
    let inner = piece.trim_matches(['_', '*']);
    inner.contains(['_', '\\', '=', '{', '}', '<', '>', '$', '|'])
        || ["::", "->", "()", "&&"].iter().any(|s| inner.contains(s))
        || piece.strip_prefix("--").is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_lowercase()))
}

/// `fileName`: a small letter before a capital one.
pub(crate) fn is_camel(word: &str) -> bool {
    let mut small = false;
    word.chars().any(|c| {
        let hit = small && c.is_uppercase();
        small = c.is_lowercase();
        hit
    })
}

/// The parts of `text` between two backticks.
fn quoted_code(text: &str) -> Vec<Range<usize>> {
    let mut ticks = text.match_indices('`').map(|(at, _)| at);
    let mut out = Vec::new();
    while let (Some(a), Some(b)) = (ticks.next(), ticks.next()) {
        out.push(a..b + 1);
    }
    out
}

/// Whether nobody checks this word by itself: one letter, a number, another script, capitals.
pub(crate) fn is_left_alone(word: &str, options: WordOptions) -> bool {
    word.chars().filter(|c| c.is_alphabetic()).take(2).count() < 2
        || word.chars().any(|c| c.is_numeric() || !is_latin(c) && !is_apostrophe(c) && !is_hyphen(c))
        || (!options.capitals && crate::case::cap_of(word) == crate::case::Cap::All)
}

/// The words of `text`. Nothing in `skip` is one (what the editor knows to be code, a field or a link).
#[must_use]
pub fn words<'a>(text: &'a str, options: WordOptions, skip: &[Range<usize>]) -> Vec<Word<'a>> {
    let mut end = text.len().min(limits::PARAGRAPH_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let cut = end < text.len();
    let mut text = text.get(..end).unwrap_or_default();
    if cut {
        // no half word at the end
        text = text.rfind(char::is_whitespace).and_then(|at| text.get(..at)).unwrap_or_default();
    }
    let mut skipped: Vec<Range<usize>> = quoted_code(text);
    skipped.extend(skip.iter().filter(|r| r.start < r.end).cloned());
    skipped.sort_unstable_by_key(|r| (r.start, r.end));
    // one behind the other, none inside another
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(skipped.len());
    for r in skipped {
        match merged.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    let mut out = Vec::new();
    let mut at = 0;
    for piece in text.split_inclusive(char::is_whitespace) {
        let start = at;
        at += piece.len();
        let bare = piece.trim_end();
        let around = |c: char| {
            matches!(c, '"' | '\'' | '„' | '“' | '”' | '‚' | '‘' | '’' | '»' | '«' | '›' | '‹' | ',' | ';' | ':' | '!' | '?' | '…')
        };
        let outer = bare.trim_start_matches(around).trim_end_matches(|c| around(c) || c == '.');
        let bracket = |c: char| matches!(c, '(' | ')' | '[' | ']');
        let inner = outer.trim_start_matches(|c| around(c) || bracket(c));
        let inner = inner.trim_end_matches(|c| around(c) || bracket(c) || c == '.');
        // call() is code by its brackets, (azlin.io) is an address without them
        if is_address(inner) || is_code(outer) {
            continue;
        }
        in_piece(text, start, bare, options, &merged, &mut out);
    }
    out
}

/// The words of `piece`, which starts at `start` of `text`.
fn in_piece<'a>(
    text: &'a str,
    start: usize,
    piece: &str,
    options: WordOptions,
    skip: &[Range<usize>],
    out: &mut Vec<Word<'a>>,
) {
    let letters: Vec<(usize, char)> = piece.char_indices().map(|(at, c)| (start + at, c)).collect();
    let char_at = |i: usize| letters.get(i).map(|(_, c)| *c);
    let place = |i: usize| letters.get(i).map_or(start + piece.len(), |(at, _)| *at);
    let mut i = 0;
    while i < letters.len() {
        if !char_at(i).is_some_and(char::is_alphanumeric) {
            i += 1;
            continue;
        }
        let first = i;
        let mut has_digit = false;
        while let Some(c) = char_at(i) {
            let joins = (is_hyphen(c) || is_apostrophe(c)) && char_at(i + 1).is_some_and(char::is_alphanumeric);
            if !(is_word_char(c) || joins) {
                break;
            }
            has_digit |= c.is_numeric();
            i += 1;
        }
        let mut push = |from: usize, to: usize| {
            let range = place(from)..place(to);
            let Some(word) = text.get(range.clone()) else { return };
            // the first skipped part that ends behind the start of the word
            let next = skip.partition_point(|r| r.end <= range.start);
            if is_left_alone(word, options) || skip.get(next).is_some_and(|r| r.start < range.end) {
                return;
            }
            let hyphen = |i: Option<usize>| i.and_then(char_at).is_some_and(is_hyphen);
            out.push(Word {
                text: word,
                hyphen_before: hyphen(from.checked_sub(1)),
                hyphen_after: hyphen(Some(to)),
                dot_after: char_at(to) == Some('.'),
                range,
            });
        };
        if has_digit {
            // 3D-Modell: the parts without a number
            let mut from = first;
            for k in first..=i {
                if k == i || char_at(k).is_some_and(is_hyphen) {
                    if k > from {
                        push(from, k);
                    }
                    from = k + 1;
                }
            }
        } else {
            push(first, i);
        }
    }
}

#[cfg(test)]
#[path = "words_test.rs"]
mod words_test;
