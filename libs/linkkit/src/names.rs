//! The names of the files as a visitor sees and saves them. Whoever made the link wrote them: a name is never a way
//! out of the folder in which it is saved, and it looks like what it is.
//!
//! What a name may be says the one table of `azlin-beneath`. There a bad name is refused, because a synced folder has
//! to have the same names everywhere. Here it is changed, because the visitor wants the file: `.git/hooks/pre-commit` is
//! saved as `_.git/hooks/pre-commit`, where no program looks for it.

use std::collections::{BTreeMap, BTreeSet};

use azlin_beneath::{
    name::{name_problem, NameProblem, System},
    shared::is_invisible,
    Meaning, SharedName,
};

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
    for c in text.chars().filter(|c| !is_invisible(*c)) {
        let c = if is_no_sign_of_a_name(c) { '_' } else { c };
        if out.len() + c.len_utf8() > PART_MAX {
            break;
        }
        out.push(c);
    }
    // Also "." and "..": of these nothing is left.
    let out = out.trim_end_matches(['.', ' ']).trim_start();
    if out.is_empty() || is_ordinary(out) {
        out.to_string()
    } else {
        format!("_{out}")
    }
}

/// Whether some disk does not take this sign in a name, or whether it begins a new line.
fn is_no_sign_of_a_name(c: char) -> bool {
    let of_signs = |problem: NameProblem| match problem {
        NameProblem::Nul
        | NameProblem::Backslash
        | NameProblem::Colon
        | NameProblem::WindowsCharacter
        | NameProblem::ControlBelowSpace
        | NameProblem::OtherControl
        | NameProblem::Noncharacter => true,
        NameProblem::Empty
        | NameProblem::Dot
        | NameProblem::DotDot
        | NameProblem::TrailingDotOrSpace
        | NameProblem::DeviceName
        | NameProblem::TooLong => false,
    };
    ends_a_line(c) || name_problem(c.encode_utf8(&mut [0; 4]), of_signs).is_some()
}

/// Whether a text goes on in a new line after this sign, or whether it is a control character.
pub(crate) fn ends_a_line(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// Whether every system takes this name for a file like any other: no device of Windows, and no folder in which git or
/// our own programs look for something to start.
fn is_ordinary(name: &str) -> bool {
    SharedName::new(name).is_ok_and(|name| {
        name.meaning() == Meaning::Ordinary && System::ALL.iter().all(|system| name.on(*system).is_ok())
    })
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
