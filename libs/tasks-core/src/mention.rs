//! Naming somebody in a comment: `@Anna Weber` as it is typed and shown.
//!
//! The text keeps the id of the person, `@{person-7}`, so it still means her when her name changes, and two people with one name are told
//! apart.

use crate::sheet::Person;

const OPEN: &str = "@{";
/// The longest id that is taken for one.
const ID: usize = 200;

/// A part of a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Piece<'a> {
    /// Text as it is.
    Text(&'a str),
    /// A person of the team, by his id.
    Person(&'a str),
}

/// The parts of a text, in order.
#[must_use]
pub fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    let (mut rest, mut from) = (text, 0);
    while let Some(at) = rest.get(from..).and_then(|part| part.find(OPEN)).map(|at| at + from) {
        let id = rest.get(at + OPEN.len()..).and_then(|part| part.split_once('}')).map(|(id, _)| id);
        match id.filter(|id| !id.is_empty() && id.len() <= ID && !id.contains(char::is_whitespace)) {
            Some(id) => {
                pieces.extend(rest.get(..at).filter(|before| !before.is_empty()).map(Piece::Text));
                pieces.push(Piece::Person(id));
                rest = rest.get(at + OPEN.len() + id.len() + 1..).unwrap_or_default();
                from = 0;
            }
            // Somebody typed these two characters.
            None => from = at + OPEN.len(),
        }
    }
    if !rest.is_empty() {
        pieces.push(Piece::Text(rest));
    }
    pieces
}

/// Whether a text names this person.
#[must_use]
pub fn names(text: &str, person: &Person) -> bool {
    match person {
        Person::Member(id) => pieces(text).contains(&Piece::Person(id)),
        Person::Outside(_) => false,
    }
}

/// The text as people read it. `name_of`: the name that belongs to an id.
#[must_use]
pub fn shown(text: &str, name_of: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    for piece in pieces(text) {
        match piece {
            Piece::Text(text) => out.push_str(text),
            Piece::Person(id) => {
                out.push('@');
                out.push_str(name_of(id).as_deref().unwrap_or(id));
            }
        }
    }
    out
}

/// How many bytes at the start of `text` are the name `name`, in large or small letters.
fn starts_with(text: &str, name: &str) -> Option<usize> {
    let mut rest = text.chars();
    for want in name.chars() {
        let is = rest.next()?;
        if !is.to_lowercase().eq(want.to_lowercase()) {
            return None;
        }
    }
    // `@Ann` is not the beginning of `@Anna`.
    let end = text.len() - rest.as_str().len();
    if rest.next().is_some_and(char::is_alphanumeric) { None } else { Some(end) }
}

/// The text to keep, from the text that was typed: `@` and the name of somebody in `people` (id and name) becomes the person. The longest
/// name that fits counts. A name that two people have stays text: nobody can say which one is meant.
#[must_use]
pub fn typed(text: &str, people: &[(String, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('@') {
        out.push_str(before);
        // An `@` in the middle of a word is an address: anna@example.com.
        let is_start = !before.chars().next_back().is_some_and(char::is_alphanumeric);
        let mut best: Option<(usize, Option<&str>)> = None;
        for (id, name) in people.iter().filter(|(_, name)| is_start && !name.trim().is_empty()) {
            let Some(end) = starts_with(after, name.trim()) else { continue };
            match best {
                Some((longest, _)) if longest > end => {}
                Some((longest, _)) if longest == end => best = Some((end, None)),
                Some(_) | None => best = Some((end, Some(id))),
            }
        }
        match best {
            Some((end, Some(id))) => {
                out.push_str(OPEN);
                out.push_str(id);
                out.push('}');
                rest = after.get(end..).unwrap_or_default();
            }
            Some((_, None)) | None => {
                out.push('@');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// What was typed of a name after the last `@`, while it is being typed: the window offers the people whose names fit.
#[must_use]
pub fn begun(text: &str) -> Option<&str> {
    let (before, after) = text.rsplit_once('@')?;
    let is_start = !before.chars().next_back().is_some_and(char::is_alphanumeric);
    let is_name = after.chars().count() <= 40 && after.split_whitespace().count() <= 3 && !after.contains(['\n', '}', '{']);
    if is_start && is_name && !after.ends_with("  ") { Some(after) } else { None }
}

#[cfg(test)]
#[path = "mention_test.rs"]
mod tests;
