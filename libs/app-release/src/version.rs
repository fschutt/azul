//! Which of two versions is the newer one, as semantic versioning 2.0.0 orders them (section 11): the numbers one by one, a version
//! with a pre-release part below the one without, pre-release parts one by one. What follows a `+` does not count.
//!
//! azul-layout's updater orders versions the same way for the apps of other people. A program without libazul cannot call it.

use std::cmp::Ordering;

/// Compares `a` with `b`. The empty text, which is no version yet, comes before every version.
#[must_use]
pub fn compare(a: &str, b: &str) -> Ordering {
    if a.is_empty() || b.is_empty() {
        return b.is_empty().cmp(&a.is_empty());
    }
    let ((core_a, pre_a), (core_b, pre_b)) = (split(a), split(b));
    parts(core_a, core_b).then_with(|| match (pre_a, pre_b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => parts(x, y),
    })
}

/// Whether `a` is newer than `b`.
#[must_use]
pub fn newer(a: &str, b: &str) -> bool {
    compare(a, b) == Ordering::Greater
}

fn split(version: &str) -> (&str, Option<&str>) {
    let version = version.split_once('+').map_or(version, |(head, _)| head);
    match version.split_once('-') {
        Some((core, pre)) if !pre.is_empty() => (core, Some(pre)),
        Some((core, _)) => (core, None),
        None => (version, None),
    }
}

/// Part by part: numbers as numbers and below words, words in ASCII order, the shorter list first when it is the start of the other.
fn parts(a: &str, b: &str) -> Ordering {
    let (mut xs, mut ys) = (a.split('.'), b.split('.'));
    loop {
        let (x, y) = match (xs.next(), ys.next()) {
            (None, None) => return Ordering::Equal,
            (Some(_), None) => return Ordering::Greater,
            (None, Some(_)) => return Ordering::Less,
            (Some(x), Some(y)) => (x, y),
        };
        let order = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => x.cmp(y),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// Whether `text` is a version a list may name: `1.2.3` with at most a pre-release and a build part, a word that a file name can
/// carry, at most 64 characters.
///
/// A part of the pre-release is a number or a word, not both: `1.0.0-rc.10` is a version and `1.0.0-rc10` is none. The order compares
/// `rc10` as a word and would put it before `rc9`.
#[must_use]
pub fn is_version(text: &str) -> bool {
    let (core, pre) = split(text);
    let is_mixed = |part: &str| {
        part.bytes().any(|b| b.is_ascii_digit()) && !part.bytes().all(|b| b.is_ascii_digit())
    };
    crate::text::is_word(text, 64)
        && core.split('.').count() >= 2
        && core
            .split('.')
            .all(|part| crate::text::number(part).is_some())
        && !pre.is_some_and(|pre| pre.split('.').any(is_mixed))
}

#[cfg(test)]
#[path = "version_test.rs"]
mod tests;
