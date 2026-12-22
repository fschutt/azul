//! The database statements of a page as the admin reads them: the text of each one, joined to the list that the signed package holds. The
//! text travels beside the package, because a visitor must not read it there; its digest is in the signed request, and each text must have
//! the id that its handle stands for (`azproxy::relay::store::parse_entries` checks it).
//!
//! A statement is known by all of it ([`Sql::mark`]): the text, whether it is a read, its database, and where each value comes from. The
//! handle is a word that the publisher writes, and a value that is fixed stands in the text file only, so neither the handle nor the text
//! alone says that a statement is the one that was approved.

use std::collections::BTreeSet;

use azproxy::{
    relay::store::parse_entries,
    sqlgate::{
        allowlist::{Entry, Kind, Rule},
        normalize::Value,
        resultcache::{tables_of, Tables},
    },
};
use azlin_sdt::text::hex;
use azul_crypto::hash::{hash_parts, HashRole};

/// One statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Sql {
    pub(crate) handle: String,
    /// The hash of everything the statement is: what an approval keeps.
    pub(crate) mark: String,
    pub(crate) name: String,
    pub(crate) text: String,
    pub(crate) writes: bool,
    /// Empty when the text does not say them plainly.
    pub(crate) tables: Vec<String>,
    pub(crate) columns: Vec<String>,
    /// Where each value of the text comes from, in order.
    pub(crate) rules: Vec<Rule>,
    /// The version it is compared with did not have this statement.
    pub(crate) new: bool,
}

/// The statements of `manifest` with their texts from `texts`.
///
/// # Errors
///
/// The sentence of azproxy for a list or a text that does not hold together.
pub(crate) fn join(manifest: &str, texts: &str) -> Result<Vec<Sql>, String> {
    Ok(parse_entries(manifest, texts, None)?
        .into_iter()
        .map(|entry| Sql {
            tables: match tables_of(&entry.template) {
                Tables::Known(names) => with_database(&entry.template, names),
                Tables::Unknown => Vec::new(),
            },
            columns: columns_of(&entry.template),
            mark: mark_of(&entry),
            // the text decides, whatever the list calls it
            writes: entry.kind == Kind::Write || Kind::guess(&entry.template) == Kind::Write,
            handle: entry.handle,
            name: entry.name,
            rules: entry.rules,
            text: entry.template,
            new: false,
        })
        .collect())
}

/// The mark of a statement: its text, its kind, its database and the rule of every value.
fn mark_of(entry: &Entry) -> String {
    let rest = format!("{}\n{}\n{:?}", entry.kind.word(), entry.alias, entry.rules);
    hex(&hash_parts(HashRole::Id.alg(), &[b"azworkspace-statement-1\n", entry.id.as_bytes(), b"\n", rest.as_bytes()]).bytes)
}

/// A fixed value as it is shown: a text stands in quotes, so that `'1'` is not the number 1.
pub(crate) fn value_text(value: &Value) -> String {
    match value {
        Value::Int(number) => number.to_string(),
        Value::Number(text) => text.clone(),
        Value::Bytes(bytes) => std::str::from_utf8(bytes).map_or_else(|_| format!("0x{}", hex(bytes)), |text| format!("'{text}'")),
    }
}

/// `tables` as the text writes them: with the database where it names one (`other.users` is not the table `users` of the page).
fn with_database(text: &str, tables: Vec<String>) -> Vec<String> {
    let last = |name: &str| name.rsplit('.').next().unwrap_or(name).to_string();
    let mut found: Vec<String> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')' | ';' | '=')) {
        let word = word.replace('`', "").to_ascii_lowercase();
        if tables.contains(&last(&word)) && !found.contains(&word) {
            found.push(word);
        }
    }
    let missing: Vec<String> = tables.into_iter().filter(|table| !found.iter().any(|name| last(name) == *table)).collect();
    found.extend(missing);
    found
}

/// The columns that a statement reads or writes, where its text names them: the list after `SELECT`, the list in the brackets of an
/// `INSERT`, the left sides of `SET`. `*` is every column. Empty when the text is none of these.
pub(crate) fn columns_of(text: &str) -> Vec<String> {
    let upper = text.to_ascii_uppercase();
    let part = if upper.starts_with("SELECT ") {
        until(text, &upper, 7, &[" FROM "])
    } else if upper.starts_with("INSERT ") {
        text.find('(').and_then(|open| text[open + 1..].find(')').map(|close| &text[open + 1..open + 1 + close]))
    } else if let (true, Some(at)) = (upper.starts_with("UPDATE "), upper.find(" SET ")) {
        until(text, &upper, at + 5, &[" WHERE ", " ORDER ", " LIMIT "]).or_else(|| text.get(at + 5..))
    } else {
        None
    };
    let Some(part) = part else { return Vec::new() };
    let mut columns: Vec<String> = Vec::new();
    let mut seen = BTreeSet::new();
    for piece in top_level(part) {
        let name = piece.split('=').next().unwrap_or(piece).trim();
        let name = name.trim_start_matches("DISTINCT ").replace('`', "");
        if !name.is_empty() && seen.insert(name.clone()) {
            columns.push(name);
        }
    }
    columns
}

/// The text from `start` to the first of `ends`. The two texts have the same length, because only ASCII letters differ.
fn until<'a>(text: &'a str, upper: &str, start: usize, ends: &[&str]) -> Option<&'a str> {
    let rest = upper.get(start..)?;
    let end = ends.iter().filter_map(|end| rest.find(end)).min()?;
    text.get(start..start + end)
}

/// The parts of a list at its commas, but not at the ones inside brackets.
fn top_level(list: &str) -> Vec<&str> {
    let (mut parts, mut depth, mut start) = (Vec::new(), 0usize, 0usize);
    for (at, c) in list.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&list[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&list[start..]);
    parts
}

#[cfg(test)]
#[path = "ws_requests_sql_test.rs"]
mod ws_requests_sql_test;
