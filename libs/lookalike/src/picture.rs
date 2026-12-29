//! What letters look like: two names with one picture pass for each other.

use crate::{
    host::{is_blank, is_invisible, plain_letter, plain_letters},
    suffix::{body, line_of},
};

static PICTURES: &str = include_str!("../data/pictures.txt");

/// Letters an eye reads as a Latin one although Unicode's table, which compares capital with capital, keeps them apart.
fn read_as(c: char) -> Option<char> {
    Some(match c {
        'в' | 'β' => 'b',
        'є' | 'ε' | 'э' => 'e',
        'г' => 'r',
        'н' | 'һ' => 'h',
        'к' | 'κ' | 'ĸ' => 'k',
        'м' | 'ʍ' => 'm',
        'п' | 'η' | 'ո' => 'n',
        'т' | 'τ' => 't',
        'μ' => 'u',
        'ω' | 'ш' | 'ѡ' => 'w',
        'χ' => 'x',
        'ζ' => 'z',
        'ӏ' | 'ι' => 'l',
        _ => return None,
    })
}

fn is_mark(c: char) -> bool {
    matches!(u32::from(c), 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

fn push(c: char, out: &mut String) {
    if c.is_ascii_lowercase() && c != 'm' {
        out.push(c);
        return;
    }
    if c == 'ß' {
        out.push_str("ss");
        return;
    }
    if let Some(letter) = read_as(c) {
        push(letter, out);
        return;
    }
    match line_of(body(PICTURES), &format!("{:05x}", u32::from(c))) {
        Some(line) => {
            for point in line
                .split(' ')
                .skip(1)
                .filter_map(|hex| u32::from_str_radix(hex, 16).ok())
                .filter_map(char::from_u32)
            {
                out.push(read_as(point).unwrap_or(point));
            }
        }
        None => out.push(c),
    }
}

/// The picture of a name in lower case, with the accents of its letters: `m` is `rn`, `1` is `l`, `0` is `o`, a Cyrillic
/// `а` is `a`. For comparing only, never for showing.
pub(crate) fn with_accents(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 8);
    for c in name
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !is_invisible(*c))
    {
        push(c, &mut out);
    }
    out.replace("vv", "w")
}

/// The ASCII letter or digit that a person reads in `c`, as a capital: of another alphabet, full width, mathematical, circled.
/// `None` when it looks like none, or like two.
#[must_use]
pub fn read_as_ascii(c: char) -> Option<char> {
    let small = c.to_lowercase().next().unwrap_or(c);
    let seen = match c {
        _ if c.is_ascii() => Some(c),
        // a stroke: in a name it is taken for an l, among capitals it is an I
        'Ι' | 'ι' | 'І' | 'і' | 'Ӏ' | 'ӏ' => Some('I'),
        _ => plain_letter(c).or_else(|| read_as(small)).or_else(|| {
            let picture = with_accents(&c.to_string());
            let mut letters = picture.chars();
            letters.next().filter(|_| letters.next().is_none())
        }),
    };
    seen.filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase())
}

/// A picture without the accents.
pub(crate) fn bare(picture: &str) -> String {
    picture.chars().filter(|c| !is_mark(*c)).collect()
}

/// What a person reads in the name of somebody, to compare two of them. For comparing only, never for showing.
///
/// Letters of other alphabets are the ones they look like, as in [`read_as_ascii`]. What looks the same in many fonts is one letter:
/// `I`, `l`, `i`, `1` and `|`, or `0` and `o`. Capitals, spaces, signs and accents do not count, so an accent that is a sign of its
/// own (`e` and U+0308) is no other name than the ready-made letter (`ë`). A name without a letter is the signs it shows.
#[must_use]
pub fn name_as_read(name: &str) -> String {
    let shown: String = name
        .chars()
        .filter(|c| !(is_invisible(*c) || is_blank(*c) || c.is_whitespace() || c.is_control()))
        .map(|c| if c == '|' { 'l' } else { c })
        .collect();
    let read = bare(&with_accents(&plain_letters(&shown))).replace('m', "rn").replace('i', "l");
    let letters: String = read.chars().filter(|c| c.is_alphanumeric()).collect();
    if letters.is_empty() {
        shown
    } else {
        letters
    }
}

/// The letters a finger typed: the picture without accents, but `m` stays one letter, so that typing errors are counted
/// by the letter.
pub(crate) fn letters(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !is_invisible(*c))
    {
        if c == 'm' || read_as(c) == Some('m') {
            out.push('m');
        } else {
            push(c, &mut out);
        }
    }
    bare(&out)
}

/// Why two names that differ have one picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trick {
    /// Only accents differ: müller and muller, straße and strasse. For people two names.
    Accents,
    /// A 0 for an o, a 1 for an l.
    Figures,
    /// rn for m, vv for w. Honest words do this too: modern and modem.
    Shapes,
    /// A letter of another alphabet.
    Foreign,
}

/// The ordinary letters of the languages written in Latin letters.
fn is_latin(c: char) -> bool {
    c.is_ascii() || is_mark(c) || matches!(u32::from(c), 0xDF..=0x24F | 0x1E00..=0x1EFF)
}

/// Why `typed` and `known`, two names with one bare picture, are not the same.
pub(crate) fn trick(typed: &str, known: &str) -> Trick {
    if typed.chars().any(|c| !is_latin(c)) && known.chars().all(is_latin) {
        return Trick::Foreign;
    }
    let without = |s: &str| {
        s.chars()
            .map(|c| {
                if c.is_ascii() {
                    c.to_string()
                } else {
                    bare(&with_accents(&c.to_string()))
                }
            })
            .collect::<String>()
    };
    let (typed, known) = (without(typed), without(known));
    // an ü that was written out: mueller. The accent makes an m two letters here as well, so both sides are compared the same way
    if typed == known {
        return Trick::Accents;
    }
    let figures = |s: &str| s.replace('0', "o").replace('1', "l");
    if figures(&typed) == figures(&known) {
        Trick::Figures
    } else {
        Trick::Shapes
    }
}

/// Whether the letters of `label` come from two alphabets that share shapes (Latin with Cyrillic or Greek), which no
/// honest name does.
pub(crate) fn is_mixed(label: &str) -> bool {
    let (mut latin, mut other) = (false, false);
    for c in label.chars() {
        match u32::from(c) {
            0x61..=0x7A | 0xDF..=0x24F | 0x250..=0x2AF | 0x1E00..=0x1EFF => latin = true,
            0x370..=0x52F
            | 0x531..=0x587
            | 0x13A0..=0x13FF
            | 0x1C80..=0x1C8F
            | 0x1F00..=0x1FFF
            | 0x2DE0..=0x2DFF
            | 0xA640..=0xA69F
            | 0xAB70..=0xABBF => other = true,
            _ => {}
        }
    }
    latin && other
}

#[cfg(test)]
#[path = "picture_test.rs"]
mod picture_test;
