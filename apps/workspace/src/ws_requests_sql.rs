//! The database statements of a page as the admin reads them: the text of each one, joined to the list that the signed package holds. The
//! text travels beside the package, because a visitor must not read it there; its digest is in the signed request, and each text must have
//! the id that its handle stands for (`azproxy::relay::store::parse_entries` checks it).

use azproxy::{
    relay::store::parse_entries,
    sqlgate::{
        allowlist::Kind,
        resultcache::{tables_of, Tables},
    },
};

/// The most names of columns that are shown for one statement.
const MAX_COLUMNS: usize = 40;

/// One statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Sql {
    pub(crate) handle: String,
    /// The hash of the text.
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) text: String,
    pub(crate) writes: bool,
    /// Empty when the text does not say them plainly.
    pub(crate) tables: Vec<String>,
    pub(crate) columns: Vec<String>,
    /// The version it is compared with did not have this text.
    pub(crate) new: bool,
}

/// The statements of `manifest` with their texts from `texts`.
///
/// # Errors
///
/// The sentence of azproxy for a list or a text that does not hold together.
pub(crate) fn join(manifest: &str, texts: &str) -> Result<Vec<Sql>, String> {
    Ok(parse_entries(manifest, texts)?
        .into_iter()
        .map(|entry| Sql {
            tables: match tables_of(&entry.template) {
                Tables::Known(names) => names,
                Tables::Unknown => Vec::new(),
            },
            columns: columns_of(&entry.template),
            handle: entry.handle,
            id: entry.id,
            name: entry.name,
            writes: entry.kind == Kind::Write,
            text: entry.template,
            new: false,
        })
        .collect())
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
    for piece in top_level(part) {
        let name = piece.split('=').next().unwrap_or(piece).trim();
        let name = name.trim_start_matches("DISTINCT ").replace('`', "");
        if !name.is_empty() && !columns.contains(&name) && columns.len() < MAX_COLUMNS {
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
