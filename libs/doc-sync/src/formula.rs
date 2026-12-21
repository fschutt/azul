//! The references in a formula as the ids of rows and columns.
//!
//! `=A5*2` names the row that is the fifth now. When somebody inserts a row above at the same time, it has
//! to say `A6` for everybody, and the formulas the sheet's engine rewrites for that are no changes at all.

use std::sync::Arc;

use crate::{
    id::Id,
    model::{axis, CELLS, NAME, SHEETS, SHEET_COLS},
    op::{Kind, Owner, Part, Place, Value},
    state::State,
};

const LOST: &str = "#REF!";

/// `A` for 0, `AA` for 26.
#[must_use]
pub fn column_name(mut index: u64) -> String {
    let mut out: Vec<char> = Vec::new();
    loop {
        out.push(char::from(b'A' + (index % 26) as u8));
        match index / 26 {
            0 => break,
            more => index = more - 1,
        }
    }
    out.iter().rev().collect()
}

fn column_index(name: &str) -> Option<u64> {
    let mut n = 0u64;
    for c in name.chars() {
        let digit = u64::from(c.to_ascii_uppercase()).checked_sub(u64::from(b'A')).filter(|d| *d < 26 && c.is_ascii_alphabetic())?;
        n = n.checked_mul(26)?.checked_add(digit + 1)?;
    }
    n.checked_sub(1).filter(|n| *n < SHEET_COLS)
}

fn number(text: &str) -> Option<u64> {
    text.parse::<u64>().ok()?.checked_sub(1)
}

/// The rows and columns of the grid the row `row` is in.
fn grid_of(state: &State, row: Id) -> Option<(Place, Place)> {
    let rows = state.home_of(row)?.clone();
    let cols = axis(rows.owner, rows.name.strip_suffix(".r")?, false);
    Some((rows, cols))
}

fn sheet_named(state: &State, name: &str) -> Option<Id> {
    let segs = state.segments(&Place::new(Owner::Root, Kind::List, SHEETS));
    let mut ids = segs.into_iter().flat_map(|s| (0..s.len).map(move |k| s.item.plus(k)));
    ids.find(|id| state.field(Owner::Item(*id), NAME).shown.as_text().is_some_and(|n| n.eq_ignore_ascii_case(name)))
}

/// One reference at the start of `text`: its column, its row, the `$` before each, and its length.
struct Found<'a> {
    col: Option<&'a str>,
    row: Option<&'a str>,
    fixed: (bool, bool),
    len: usize,
}

fn reference(text: &str) -> Option<Found<'_>> {
    let bytes = text.as_bytes();
    let take = |from: usize, ok: fn(&u8) -> bool| bytes.iter().skip(from).take_while(|b| ok(b)).count();
    let dollar = |at: usize| usize::from(bytes.get(at) == Some(&b'$'));
    let a = dollar(0);
    let letters = take(a, u8::is_ascii_alphabetic);
    let b = if letters > 0 { dollar(a + letters) } else { 0 };
    let digits = take(a + letters + b, u8::is_ascii_digit);
    let len = a + letters + b + digits;
    let after = text.get(len..)?.chars().next();
    if letters > 3 || (letters == 0 && digits == 0) || (digits == 0 && b > 0) {
        return None;
    }
    if after.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '(' | '!' | '$')) {
        return None;
    }
    let col = (letters > 0).then(|| text.get(a..a + letters)).flatten();
    let row = (digits > 0).then(|| text.get(len - digits..len)).flatten();
    Some(Found { col, row, fixed: (a > 0 && letters > 0, if letters > 0 { b > 0 } else { a > 0 }), len })
}

/// The formula `text` of the cell in `row`, with ids in it. What names nothing stays as it is written.
pub(crate) fn read(state: &State, row: Id, text: &str) -> Value {
    let Some(own) = grid_of(state, row) else { return Value::text(text) };
    let mut parts: Vec<Part> = Vec::new();
    let mut plain = String::new();
    let mut grid = own.clone();
    let mut rest = text;
    let mut before: Option<char> = None;
    let flush = |plain: &mut String, parts: &mut Vec<Part>| {
        if !plain.is_empty() {
            parts.push(Part::Text(Arc::from(std::mem::take(plain).as_str())));
        }
    };
    let ids = |grid: &(Place, Place), found: &Found<'_>| -> Option<(Option<Id>, Option<Id>)> {
        let of = |place: &Place, index: Option<u64>| state.places.get(place)?.id_at(index?);
        let col = found.col.map(|c| of(&grid.1, column_index(c)));
        let row = found.row.map(|r| of(&grid.0, number(r)));
        match (col, row) {
            (Some(None), _) | (_, Some(None)) => None,
            (c, r) => Some((c.flatten(), r.flatten())),
        }
    };
    let push = |found: &Found<'_>, (col, row): (Option<Id>, Option<Id>), plain: &mut String, parts: &mut Vec<Part>| {
        for (id, fixed, is_col) in [(col, found.fixed.0, true), (row, found.fixed.1, false)] {
            let Some(id) = id else { continue };
            if fixed {
                plain.push('$');
            }
            flush(plain, parts);
            parts.push(if is_col { Part::Col(id) } else { Part::Row(id) });
        }
    };
    while let Some(c) = rest.chars().next() {
        let begins = !before.is_some_and(|b| b.is_alphanumeric() || matches!(b, '_' | '.' | '$'));
        // A text in quotes, or a sheet's name in single ones.
        if c == '"' || c == '\'' {
            let end = closing(rest, c);
            let word = rest.get(..end).unwrap_or(rest);
            let after = rest.get(end..).unwrap_or_default();
            if c == '\'' && after.starts_with('!') {
                let name = word.trim_matches('\'').replace("''", "'");
                if let Some(other) = sheet(state, &name, &mut grid) {
                    flush(&mut plain, &mut parts);
                    parts.push(Part::Sheet(other));
                    (rest, before) = (after, Some('\''));
                    continue;
                }
            }
            plain.push_str(word);
            (rest, before) = (after, Some(c));
            if c == '\'' && after.starts_with('!') {
                (rest, before) = (foreign(after, &mut plain), Some('0'));
            }
            continue;
        }
        if begins {
            if let Some(found) = reference(rest) {
                let after = rest.get(found.len..).unwrap_or_default();
                let full = found.col.is_some() && found.row.is_some();
                if full {
                    if let Some(at) = ids(&grid, &found) {
                        push(&found, at, &mut plain, &mut parts);
                        (rest, before) = (after, Some('0'));
                        if !rest.starts_with(':') {
                            grid = own.clone();
                        }
                        continue;
                    }
                } else if let Some(other) = after.strip_prefix(':').and_then(reference) {
                    // Whole columns or rows: `A:C`, `2:5`.
                    let alike = found.col.is_some() == other.col.is_some() && found.row.is_some() == other.row.is_some();
                    if let (true, Some(a), Some(b)) = (alike, ids(&grid, &found), ids(&grid, &other)) {
                        push(&found, a, &mut plain, &mut parts);
                        plain.push(':');
                        push(&other, b, &mut plain, &mut parts);
                        (rest, before) = (after.get(1 + other.len..).unwrap_or_default(), Some('0'));
                        grid = own.clone();
                        continue;
                    }
                }
            }
            let word = rest.char_indices().find(|(_, c)| !(c.is_alphanumeric() || matches!(c, '_' | '.')));
            let end = word.map_or(rest.len(), |(at, _)| at);
            let after = rest.get(end..).unwrap_or_default();
            if end > 0 {
                let word = rest.get(..end).unwrap_or_default();
                if after.starts_with('!') {
                    if let Some(other) = sheet(state, word, &mut grid) {
                        flush(&mut plain, &mut parts);
                        parts.push(Part::Sheet(other));
                        (rest, before) = (after, Some('\''));
                        continue;
                    }
                }
                plain.push_str(word);
                (rest, before) = (after, word.chars().last());
                if after.starts_with('!') {
                    (rest, before) = (foreign(after, &mut plain), Some('0'));
                }
                continue;
            }
        }
        if !matches!(c, '!' | ':') {
            grid = own.clone();
        }
        plain.push(c);
        (rest, before) = (rest.get(c.len_utf8()..).unwrap_or_default(), Some(c));
    }
    flush(&mut plain, &mut parts);
    if parts.iter().all(|p| matches!(p, Part::Text(_))) { Value::text(text) } else { Value::Formula(Arc::from(parts)) }
}

/// The `!` and the cells of a sheet that is not there stay as they are written.
fn foreign<'a>(after: &'a str, plain: &mut String) -> &'a str {
    let mut rest = after;
    for sign in ['!', ':'] {
        let Some(found) = rest.strip_prefix(sign).and_then(reference) else { break };
        let (cells, more) = rest.split_at((1 + found.len).min(rest.len()));
        plain.push_str(cells);
        rest = more;
    }
    if rest.len() == after.len() {
        plain.push('!');
        rest = after.strip_prefix('!').unwrap_or(after);
    }
    rest
}

/// Finds the sheet and makes its cells the ones the next reference names.
fn sheet(state: &State, name: &str, grid: &mut (Place, Place)) -> Option<Id> {
    let id = sheet_named(state, name)?;
    let rows = axis(Owner::Item(id), CELLS, true);
    state.places.get(&rows)?;
    *grid = (rows, axis(Owner::Item(id), CELLS, false));
    Some(id)
}

/// Where the quoted word at the start of `text` ends; a doubled quote is one inside it.
fn closing(text: &str, quote: char) -> usize {
    let mut open = false;
    for (at, c) in text.char_indices() {
        if c == quote {
            open = !open;
        } else if !open {
            return at;
        }
    }
    text.len()
}

/// The formula as it reads now.
pub(crate) fn show(state: &State, parts: &[Part]) -> String {
    // Where a row or a column is now; a removed one gives the place it was at.
    let index = |id: &Id| state.home_axis(*id).and_then(|seq| seq.index_of(*id));
    let ends_range = |ix: usize| {
        // The part before it, without its own column, is a `:` after a reference.
        let mut before = parts.get(..ix).unwrap_or_default().iter().rev().skip_while(|p| match p {
            Part::Col(_) => true,
            Part::Text(t) => &**t == "$",
            _ => false,
        });
        matches!(before.next(), Some(Part::Text(t)) if matches!(&**t, ":" | ":$"))
    };
    let begins_range = |ix: usize| {
        let mut after = parts.get(ix + 1..).unwrap_or_default().iter().skip_while(|p| match p {
            Part::Row(_) => true,
            Part::Text(t) => &**t == "$",
            _ => false,
        });
        matches!(after.next(), Some(Part::Text(t)) if matches!(&**t, ":" | ":$"))
    };
    // Whether something is left between the two ends of a range.
    let alike = |a: &Part, b: &Part| matches!((a, b), (Part::Row(_), Part::Row(_)) | (Part::Col(_), Part::Col(_)));
    let left = |ix: usize, starts: bool| {
        let Some(part) = parts.get(ix) else { return false };
        let other = if starts {
            parts.get(ix + 1..).unwrap_or_default().iter().find(|p| alike(p, part))
        } else {
            parts.get(..ix).unwrap_or_default().iter().rev().find(|p| alike(p, part))
        };
        let Some(other) = other else { return false };
        let (from, to) = if starts { (part, other) } else { (other, part) };
        let at = |p: &Part| if let Part::Row(id) | Part::Col(id) = p { index(id) } else { None };
        match (at(from), at(to)) {
            (Some((from, _)), Some((to, shown))) => from < to + u64::from(shown),
            _ => false,
        }
    };
    let mut out = String::new();
    let mut lost = false;
    for (ix, part) in parts.iter().enumerate() {
        match part {
            Part::Text(t) => {
                if !(lost && &**t == "$") {
                    out.push_str(t);
                    lost = false;
                }
            }
            Part::Sheet(id) => {
                let name = state.field(Owner::Item(*id), NAME).shown;
                let there = state.shows(*id);
                match name.as_text().filter(|_| there) {
                    Some(n) if n.chars().all(|c| c.is_alphanumeric() || c == '_') && !n.starts_with(|c: char| c.is_ascii_digit()) => {
                        out.push_str(n);
                    }
                    Some(n) => {
                        out.push('\'');
                        out.push_str(&n.replace('\'', "''"));
                        out.push('\'');
                    }
                    None => out.push_str(LOST),
                }
                lost = false;
            }
            Part::Row(id) | Part::Col(id) => {
                let at = match index(id) {
                    Some((at, true)) => Some(at),
                    // A range that loses an end gets smaller.
                    Some((at, false)) if ends_range(ix) && left(ix, false) => at.checked_sub(1),
                    Some((at, false)) if begins_range(ix) && left(ix, true) => Some(at),
                    _ => None,
                };
                match at {
                    _ if lost => {}
                    Some(at) if matches!(part, Part::Row(_)) => out.push_str(&(at + 1).to_string()),
                    Some(at) => out.push_str(&column_name(at)),
                    None => {
                        if matches!(part, Part::Row(_)) {
                            // The column before it belongs to the lost reference.
                            let keep = out.trim_end_matches('$').trim_end_matches(|c: char| c.is_ascii_uppercase());
                            let keep = keep.trim_end_matches('$').len();
                            let col = parts.get(..ix).unwrap_or_default().iter().rev();
                            let col = col.take(2).any(|p| matches!(p, Part::Col(_)));
                            if col {
                                out.truncate(keep);
                            }
                        }
                        if out.ends_with('$') {
                            out.pop();
                        }
                        out.push_str(LOST);
                        lost = matches!(part, Part::Col(_));
                    }
                }
                if matches!(part, Part::Row(_)) {
                    lost = false;
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "formula_test.rs"]
mod formula_test;
