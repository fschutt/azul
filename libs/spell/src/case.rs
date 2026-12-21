//! Capital letters of a word.

/// How a word is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cap {
    /// No capital letter.
    None,
    /// The first letter only.
    Init,
    /// Every letter, at least two.
    All,
    /// Anything else (`McDonald`, `iPhone`).
    Mixed,
}

pub(crate) fn cap_of(word: &str) -> Cap {
    let (mut upper, mut lower, mut first_upper, mut seen) = (0usize, 0usize, false, false);
    for c in word.chars() {
        // STRAßE is written in capitals: the sharp s has none in most keyboards
        if c == 'ß' {
            seen = true;
            continue;
        }
        if c.is_uppercase() {
            upper += 1;
            if !seen {
                first_upper = true;
            }
        } else if c.is_lowercase() {
            lower += 1;
        }
        if c.is_alphabetic() {
            seen = true;
        }
    }
    match (upper, lower) {
        (0, _) => Cap::None,
        (1, _) if first_upper => Cap::Init,
        (_, 0) => Cap::All,
        _ => Cap::Mixed,
    }
}

pub(crate) fn lower(word: &str) -> String {
    word.to_lowercase()
}

/// The first letter as a capital, the rest as it is.
pub(crate) fn title(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        // a word that starts with a sharp s does not exist; "ß".to_uppercase() would be "SS"
        Some('ß') | None => word.to_string(),
        Some(c) => c.to_uppercase().chain(chars).collect(),
    }
}

/// Every part behind an apostrophe or a hyphen with a capital letter: `d'angelo` is `D'Angelo`.
pub(crate) fn title_parts(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut start = true;
    for c in word.chars() {
        if start && c != 'ß' {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
        start = matches!(c, '\'' | '-' | '’');
    }
    out
}

/// The word in capitals (a sharp s is SS).
pub(crate) fn upper(word: &str) -> String {
    word.to_uppercase()
}

#[cfg(test)]
#[path = "case_test.rs"]
mod case_test;
