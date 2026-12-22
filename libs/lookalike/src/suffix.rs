//! Where a name ends and a public suffix begins, by the Public Suffix List (`data/suffixes.txt`; `data/make.py` writes it).

use std::cmp::Ordering;

static RULES: &str = include_str!("../data/suffixes.txt");

/// Private suffixes that work like public ones: a firm registers a name there as it does below `.com`.
static LIKE_PUBLIC: [&str; 18] = [
    "com.de", "com.se", "uk.com", "de.com", "eu.com", "us.com", "co.com", "gb.net", "uk.net",
    "se.net", "jpn.com", "br.com", "cn.com", "ru.com", "sa.com", "za.com", "gr.com", "in.net",
];

/// The lines of a file of this crate behind its head (an empty line ends it).
pub(crate) fn body(file: &'static str) -> &'static str {
    file.split_once("\n\n").map_or("", |(_, body)| body)
}

/// The line of `sorted` (lines in the order of their bytes) that begins with `key` and then ends or has a space.
pub(crate) fn line_of<'a>(sorted: &'a str, key: &str) -> Option<&'a str> {
    let bytes = sorted.as_bytes();
    let (mut low, mut high) = (0, bytes.len());
    while low < high {
        let middle = low + (high - low) / 2;
        let start = bytes[low..middle]
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(low, |at| low + at + 1);
        let end = bytes[start..]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(bytes.len(), |at| start + at);
        let line = &sorted[start..end];
        let word = line.split(' ').next().unwrap_or(line);
        match word.as_bytes().cmp(key.as_bytes()) {
            Ordering::Equal => return Some(line),
            Ordering::Less => low = end + 1,
            Ordering::Greater => high = start,
        }
    }
    None
}

/// How many labels at the end of a name are its public suffix, and whether a company rents names below it. A name whose
/// last label no rule knows has a suffix of one label.
pub(crate) fn of(labels: &[String]) -> (usize, bool) {
    let rules = body(RULES);
    let count = labels.len();
    let mut best = (1, false);
    for take in 1..=count {
        let name = labels[count - take..].join(".");
        if line_of(rules, &format!("!{name}")).is_some() {
            return (take - 1, false);
        }
        let below = labels[count - take + 1..].join(".");
        let found = line_of(rules, &name).or_else(|| {
            if below.is_empty() {
                None
            } else {
                line_of(rules, &format!("*.{below}"))
            }
        });
        if let Some(line) = found {
            best = (
                take,
                line.ends_with(" p") && !LIKE_PUBLIC.contains(&name.as_str()),
            );
        }
    }
    best
}

#[cfg(test)]
#[path = "suffix_test.rs"]
mod suffix_test;
