//! The names of the files as a visitor sees and saves them. Whoever made the link wrote them: a name is never a way
//! out of the folder in which it is saved, and it looks like what it is.

use std::collections::{BTreeMap, BTreeSet};

/// The longest part of a path, in bytes: what the file systems take, with room for a number.
const PART_MAX: usize = 240;

/// A name for each of `names`: parts with `/` between them, without `.` and `..`, without what a file system does
/// not take, and each one only once.
///
/// A list may have ten thousand equal names: the next number of each is remembered, so no number is tried twice.
#[must_use]
pub fn plain<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut taken = BTreeSet::new();
    let mut next: BTreeMap<String, usize> = BTreeMap::new();
    names
        .map(|name| {
            let parts: Vec<String> = name.split(['/', '\\']).map(part).filter(|part| !part.is_empty()).collect();
            let whole = if parts.is_empty() { String::from("file") } else { parts.join("/") };
            // Compared without case: two names that differ in that alone are one on many computers.
            if taken.insert(whole.to_lowercase()) {
                return whole;
            }
            let n = next.entry(whole.to_lowercase()).or_insert(2);
            loop {
                let one = numbered(&whole, *n);
                *n += 1;
                if taken.insert(one.to_lowercase()) {
                    return one;
                }
            }
        })
        .collect()
}

fn part(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().filter(|c| !turns(*c)) {
        let c = if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') { '_' } else { c };
        if out.len() + c.len_utf8() > PART_MAX {
            break;
        }
        out.push(c);
    }
    // Also "." and "..": of these nothing is left.
    let out = out.trim_end_matches(['.', ' ']).trim_start();
    // On Windows these names are devices, with any ending.
    let stem = out.split('.').next().unwrap_or(out).trim_end().to_ascii_uppercase();
    let port = |name: &str| stem.strip_prefix(name).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || port("COM") || port("LPT") {
        format!("_{out}")
    } else {
        out.to_string()
    }
}

/// Characters that turn the direction of a text around, or are not seen: with them "exe.txt" may be "txt.exe".
pub(crate) fn turns(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2069}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}')
}

/// `a/plan.txt` with the number 2 is `a/plan (2).txt`.
fn numbered(name: &str, n: usize) -> String {
    let (folder, file) = name.rsplit_once('/').map_or(("", name), |(folder, file)| (folder, file));
    let (stem, ending) = match file.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() => (stem, format!(".{ending}")),
        _ => (file, String::new()),
    };
    let slash = if folder.is_empty() { "" } else { "/" };
    format!("{folder}{slash}{stem} ({n}){ending}")
}

#[cfg(test)]
#[path = "names_test.rs"]
mod names_test;
