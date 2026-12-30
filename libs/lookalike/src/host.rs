//! A host name taken apart: its labels in Unicode and lower case, the public suffix, the registered domain.

use crate::{
    punycode,
    suffix::{self, body, line_of},
};

static PLAIN: &str = include_str!("../data/plain.txt");

/// The longest name that is read, in bytes. A real one has at most 253; the Unicode form of one may be longer.
const MOST_BYTES: usize = 1012;
/// The longest name in characters, and the longest label.
const MOST_CHARS: usize = 253;
const MOST_LABEL: usize = 63;

/// The characters a browser takes for the dot between two labels.
fn is_dot(c: char) -> bool {
    matches!(c, '.' | '\u{3002}' | '\u{FF0E}' | '\u{FF61}')
}

/// A character that shows nothing.
#[must_use]
pub fn is_invisible(c: char) -> bool {
    matches!(u32::from(c),
        0x00AD | 0x034F | 0x061C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F | 0x202A..=0x202E
        | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xE0000..=0xE0FFF)
}

/// A sign that shows nothing and takes up room as a space does, without being one to a program.
#[must_use]
pub fn is_blank(c: char) -> bool {
    matches!(u32::from(c), 0x115F | 0x1160 | 0x2800 | 0x3164 | 0xFFA0 | 0x13441 | 0x13442 | 0x1D159)
}

/// The invisible characters a browser leaves out before it looks a name up. The others make it another name, or none.
pub(crate) fn is_left_out(c: char) -> bool {
    matches!(u32::from(c), 0x00AD | 0x034F | 0x180B..=0x180D | 0x180F | 0x200B | 0x2060 | 0x2064 | 0xFE00..=0xFE0F | 0xFEFF | 0xE0100..=0xE01EF)
}

/// The text in lower case with plain letters, digits and dots for the ones a browser turns into plain ones (full width,
/// circled, Roman numerals).
pub(crate) fn plain_letters(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c.to_ascii_lowercase());
        } else if is_dot(c) {
            out.push('.');
        } else if let Some(line) = line_of(body(PLAIN), &format!("{:05x}", u32::from(c))) {
            out.push_str(line.split(' ').nth(1).unwrap_or(""));
        } else if c == 'ẞ' {
            out.push('ß');
        } else {
            out.extend(c.to_lowercase());
        }
    }
    out
}

/// The plain letter or digit that a browser turns `c` into.
pub(crate) fn plain_letter(c: char) -> Option<char> {
    let line = line_of(body(PLAIN), &format!("{:05x}", u32::from(c)))?;
    let mut letters = line.split(' ').nth(1)?.chars();
    letters.next().filter(|_| letters.next().is_none())
}

/// A host name of two labels or more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Host {
    /// As a person sees them, from left to right: lower case, `xn--` labels as the letters they stand for, without what is
    /// invisible.
    pub labels: Vec<String>,
    /// As the network has them.
    network: Vec<String>,
    /// How many labels at the end are the public suffix (`co.uk`: 2).
    pub suffix: usize,
    /// The suffix belongs to a company that lets strangers have names below it (`pages.dev`).
    pub hosted: bool,
    /// The registered domain is another one than it seems: an invisible character is in it, or an `xn--` label that no
    /// honest program writes. Such a name is nobody's known one, however it looks.
    pub odd: bool,
}

fn is_letter_of_a_name(c: char) -> bool {
    c == '-'
        || c == '_'
        || !(c.is_ascii_punctuation() || c.is_whitespace() || c.is_control() || is_dot(c))
}

impl Host {
    /// `None` for an address (IPv4, IPv6), a single label and anything that is no host name.
    pub fn parse(name: &str) -> Option<Host> {
        let name = name.trim();
        if name.is_empty() || name.len() > MOST_BYTES || name.chars().count() > MOST_CHARS {
            return None;
        }
        let name = plain_letters(name);
        let name = name.strip_suffix('.').unwrap_or(&name);
        let (mut labels, mut network, mut odd) = (Vec::new(), Vec::new(), Vec::new());
        for label in name.split('.') {
            if label.is_empty()
                || label.chars().count() > MOST_LABEL
                || !label
                    .chars()
                    .all(|c| is_letter_of_a_name(c) || is_invisible(c))
            {
                return None;
            }
            let decoded = label.strip_prefix("xn--").map(punycode::decode);
            let (shown, is_odd) = match &decoded {
                None => (label.to_string(), label.chars().any(is_invisible)),
                Some(Some(letters))
                    if letters
                        .chars()
                        .all(|c| is_letter_of_a_name(c) || is_invisible(c)) =>
                {
                    // what an honest program writes: letters that need it, in their plain form
                    let honest = !letters.is_ascii()
                        && !letters.chars().any(is_invisible)
                        && plain_letters(letters) == *letters
                        && label[4..] == punycode::encode(letters);
                    (plain_letters(letters), !honest)
                }
                Some(_) => (label.to_string(), true),
            };
            let shown: String = shown.chars().filter(|c| !is_invisible(*c)).collect();
            if shown.is_empty() {
                return None;
            }
            network.push(if label.is_ascii() {
                label.to_string()
            } else {
                format!("xn--{}", punycode::encode(label))
            });
            labels.push(shown);
            odd.push(is_odd);
        }
        let last = labels.last()?;
        if labels.len() < 2 || last.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let (suffix, hosted) = suffix::of(&labels);
        let registered = labels.len().saturating_sub(suffix + 1);
        let odd = odd[registered..].contains(&true);
        Some(Host {
            labels,
            network,
            suffix,
            hosted,
            odd,
        })
    }

    /// The place of the label the person who registered the name chose, `None` when the name is a public suffix itself.
    pub fn own_place(&self) -> Option<usize> {
        self.labels.len().checked_sub(self.suffix + 1)
    }

    /// The label the person who registered the name chose.
    pub fn own_label(&self) -> Option<&str> {
        self.own_place()
            .and_then(|at| self.labels.get(at))
            .map(String::as_str)
    }

    /// The public suffix, `co.uk`.
    pub fn ending(&self) -> String {
        self.labels[self.labels.len() - self.suffix..].join(".")
    }

    /// The registered domain, `example.co.uk`.
    pub fn registered(&self) -> Option<String> {
        Some(self.labels[self.own_place()?..].join("."))
    }

    /// The labels left of the registered domain and the registered label itself.
    pub fn chosen(&self) -> &[String] {
        &self.labels[..self.labels.len() - self.suffix.min(self.labels.len())]
    }

    pub fn text(&self) -> String {
        self.labels.join(".")
    }

    /// Whether this is `other` or a name below it. A name that only seems to be is not.
    pub fn is_below(&self, other: &str) -> bool {
        let whole = self.text();
        !self.odd
            && (whole == other
                || whole
                    .strip_suffix(other)
                    .is_some_and(|front| front.ends_with('.')))
    }
}

/// The part of `name` its owner registered: `example.co.uk` of `www.example.co.uk`, by the Public Suffix List with its
/// private part (`shop.pages.dev` is a registered name, `pages.dev` is not). `None` for an address, a single label and a
/// name that is a public suffix itself.
#[must_use]
pub fn registered(name: &str) -> Option<&str> {
    let host = Host::parse(name)?;
    host.own_place()?;
    let name = name.trim();
    let name = name.strip_suffix(is_dot).unwrap_or(name);
    let start = name
        .char_indices()
        .rev()
        .filter(|(_, c)| is_dot(*c))
        .nth(host.suffix)
        .map_or(0, |(at, c)| at + c.len_utf8());
    Some(&name[start..])
}

/// `name` as it can be shown to a person: lower case, and when it is not plain ASCII also in the form the network uses, so
/// that a foreign or an invisible letter is seen: `pаypal.example (xn--pypal-4ve.example)`.
#[must_use]
pub fn readable(name: &str) -> String {
    let Some(host) = Host::parse(name) else {
        return name
            .trim()
            .chars()
            .filter(|c| !is_invisible(*c) && !c.is_control())
            .take(MOST_CHARS)
            .collect();
    };
    let (letters, network) = (host.text(), host.network.join("."));
    if letters == network {
        letters
    } else {
        format!("{letters} ({network})")
    }
}

#[cfg(test)]
#[path = "host_test.rs"]
mod host_test;
