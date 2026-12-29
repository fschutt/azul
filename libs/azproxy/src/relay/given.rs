//! Runs an approved read that has rules for its rows ([`crate::sqlgate::gives`]): asks the database for what everybody may read, looks whether
//! something is held back, and says what goes out.
//!
//! Every reason to go to the server has the same answer ([`on_server`]), so a visitor who asks by hand does not learn which one it was.

use std::{collections::BTreeSet, sync::Arc};

use serde_json::Value as Json;

use crate::sqlgate::{
    gives::{counts, lists, with_marks, Answer, Count, Gives},
    normalize::{Value as SqlValue, DEFAULT_LIMITS},
};

use super::backend::{BindValue, QueryResult, RelayError};

/// The code of the answer that sends a page to the server.
pub const ON_SERVER: &str = "AZ_ON_SERVER";

fn on_server() -> RelayError {
    RelayError::Denied { code: ON_SERVER, message: "the server makes this page".to_string() }
}

/// A list as the one value that a call carries: a JSON text. `None` when one of its values is no whole number and no text.
pub fn text_of_list(values: &[SqlValue]) -> Option<BindValue> {
    let one = |value: &SqlValue| match value {
        SqlValue::Int(number) => Some(Json::from(number.to_string())),
        SqlValue::Number(_) => None,
        SqlValue::Bytes(bytes) => std::str::from_utf8(bytes).ok().map(Json::from),
    };
    values.iter().map(one).collect::<Option<Vec<Json>>>().map(|all| BindValue::Text(Json::Array(all).to_string()))
}

/// The values of a list that a call carries.
///
/// # Errors
///
/// [`RelayError::BadRequest`] for anything but a JSON text with a list of texts and numbers, and for one that is empty or too long.
pub fn list_of(value: &BindValue) -> Result<Vec<BindValue>, RelayError> {
    let wrong = || RelayError::BadRequest(format!("a list of values is a JSON text with 1 to {} texts or numbers", DEFAULT_LIMITS.max_list));
    let BindValue::Text(text) = value else { return Err(wrong()) };
    let Ok(Json::Array(all)) = serde_json::from_str::<Json>(text) else { return Err(wrong()) };
    if all.is_empty() || all.len() > DEFAULT_LIMITS.max_list || !all.iter().all(|one| one.is_string() || one.is_number()) {
        return Err(wrong());
    }
    all.iter().map(BindValue::from_json).collect()
}

/// The rules of one call.
pub struct Given {
    gives: Arc<Gives>,
    /// The statements over what is held back, with a mark for each value.
    held: Vec<String>,
    /// The statement over public and held rows together, for a list with `LIMIT ?`.
    pages: Option<String>,
    /// The values that count rows, by their place.
    counts: Vec<(usize, Count)>,
    /// The values of the list of the statement, by their places.
    list: std::ops::Range<usize>,
}

/// What a statement finds of what is held back.
enum Held {
    /// The names of the rows; none when nothing is held back.
    Names(Vec<String>),
    /// At least one row was found, and rows of this table have no names. The browser cannot be told which row is missing.
    Nameless,
}

/// How a statement is run.
type Ask<'a> = dyn Fn(&str, &[BindValue]) -> Result<QueryResult, RelayError> + 'a;

impl Given {
    /// `sizes`: how many values each slot of `template` has in this call.
    pub fn new(gives: Arc<Gives>, template: &str, sizes: &[usize]) -> Given {
        let starts: Vec<usize> = sizes.iter().scan(0, |at, size| { let start = *at; *at += size; Some(start) }).collect();
        let list = lists(template).iter().position(|is_list| *is_list).map_or(0..0, |slot| starts[slot]..starts[slot] + sizes[slot]);
        let counts = counts(template).into_iter().zip(&starts).filter_map(|(count, at)| count.map(|count| (*at, count))).collect();
        Given { pages: gives.pages().map(|sql| with_marks(sql, sizes)), held: gives.held().iter().map(|sql| with_marks(sql, sizes)).collect(), counts, list, gives }
    }

    pub fn rules(&self) -> &str {
        self.gives.source()
    }

    /// The answer to the statement `sql`, which reads what everybody may read.
    pub fn answer(&self, sql: &str, args: &[BindValue], row_cap: usize, ask: &Ask<'_>) -> Result<QueryResult, RelayError> {
        let mut result = ask(sql, args)?;
        let asked: BTreeSet<Vec<u8>> = args[self.list.clone()].iter().map(BindValue::cache_bytes).collect();
        // An answer that is cut would be taken for a whole one.
        if result.truncated || result.rows.len() > row_cap || !self.gives.is_enough(result.rows.len(), asked.len()) {
            return Err(on_server());
        }
        let mut held = match self.look_for_held(args, row_cap, ask)? {
            Held::Names(names) => names,
            Held::Nameless => {
                // The secret row may be on another page of the list. The list is read once more with the held rows in it, and when this page has the
                // same rows as before, it is right. The number of all rows is taken from this second answer, because the server's page counts the
                // held rows as well.
                let Some(pages) = &self.pages else { return Err(on_server()) };
                let both = ask(pages, args)?;
                if both.truncated || both.rows != result.rows {
                    return Err(on_server());
                }
                result.found = both.found;
                Vec::new()
            }
        };
        self.keep_parts(&mut result, args, &mut held)?;
        held.sort_unstable();
        held.dedup();
        match self.gives.without(held) {
            Answer::Goes { held } => result.held = held,
            Answer::OnServer => return Err(on_server()),
        }
        Ok(result)
    }

    /// The rows that the statement finds and that are held back.
    fn look_for_held(&self, args: &[BindValue], row_cap: usize, ask: &Ask<'_>) -> Result<Held, RelayError> {
        let mut args = args.to_vec();
        for (at, count) in &self.counts {
            // A row that is held back can be on any page of the list.
            args[*at] = BindValue::Int(match count {
                Count::Skip => 0,
                Count::Most => i64::try_from(row_cap).unwrap_or(i64::MAX),
            });
        }
        let name = self.gives.columns_of_a_row().and_then(|(_, name)| name);
        let mut names = Vec::new();
        for sql in &self.held {
            let found = ask(sql, &args)?;
            if found.truncated {
                return Err(on_server());
            }
            let at = name.and_then(|name| found.columns.iter().position(|column| column.name.eq_ignore_ascii_case(name)));
            names.extend(found.rows.iter().map(|row| at.and_then(|at| row.get(at)).and_then(text_of).unwrap_or_default()));
        }
        Ok(if names.iter().any(String::is_empty) { Held::Nameless } else { Held::Names(names) })
    }

    /// Takes what is not on the list out of each value; a row whose value has more than the list knows goes, and its name to `held`.
    fn keep_parts(&self, result: &mut QueryResult, args: &[BindValue], held: &mut Vec<String>) -> Result<(), RelayError> {
        let Some((value, name)) = self.gives.columns_of_a_row() else { return Ok(()) };
        let column = |wanted: &str| result.columns.iter().position(|column| column.name.eq_ignore_ascii_case(wanted)).ok_or_else(on_server);
        let value_at = column(value)?;
        let name_at = name.map(column).transpose()?;
        let asked = args.first().and_then(text_of);
        let mut rows = Vec::with_capacity(result.rows.len());
        for mut row in std::mem::take(&mut result.rows) {
            let name = match name_at {
                Some(at) => row.get(at).and_then(text_of),
                None => asked.clone(),
            }
            .ok_or_else(on_server)?;
            let part = match &row[value_at] {
                BindValue::Null => self.gives.part_of(&name, b"").map(|_| BindValue::Null),
                BindValue::Text(text) => self.gives.part_of(&name, text.as_bytes()).map(|part| String::from_utf8(part).map_or_else(|error| BindValue::Blob(error.into_bytes()), BindValue::Text)),
                BindValue::Blob(bytes) => self.gives.part_of(&name, bytes).map(BindValue::Blob),
                // A number is no list.
                other => text_of(other).and_then(|text| self.gives.part_of(&name, text.as_bytes())).map(|_| other.clone()),
            };
            match part {
                Some(part) => {
                    row[value_at] = part;
                    rows.push(row);
                }
                None => held.push(name),
            }
        }
        result.rows = rows;
        Ok(())
    }
}

fn text_of(value: &BindValue) -> Option<String> {
    match value.clone().as_text() {
        BindValue::Text(text) => Some(text),
        BindValue::Blob(bytes) => String::from_utf8(bytes).ok(),
        _ => None,
    }
}

#[cfg(test)]
#[path = "given_test.rs"]
mod tests;
