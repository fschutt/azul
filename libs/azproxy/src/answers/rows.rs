//! Which rows of a table a statement reads or writes, when its conditions say it: `option_name = 'x'`. WordPress writes one of its settings at a time, and
//! the answers about the others are as good as before. In doubt it is every row.

use std::{collections::HashMap, ops::Range};

use super::judge::USUAL;
use crate::sqlgate::tokens::{placed, Token};

type Placed = [(Token, Range<usize>)];

/// The bytes of a statement that are looked at when it goes by ([`crate::relay::front`]). A longer one is not whole here, and what is cut off may name other rows.
pub const LONGEST_TEXT: usize = 4_095;
/// The most values of one condition: they are remembered and compared.
const MOST_VALUES: usize = 64;
/// Databases compare a text with a longer number by a number that has no more digits than this for sure.
const MOST_DIGITS: usize = 15;

/// `column = value` or `column IN (values)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Condition {
    pub column: String,
    pub values: Vec<String>,
}

/// Rows of one table that meet all of these conditions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rows(pub Vec<Condition>);

impl Rows {
    /// Whether no row can be in both: one column would need two values. A number and a word may be the same one (the third word of an `ENUM` is 3).
    #[must_use]
    pub fn is_apart_from(&self, other: &Rows) -> bool {
        let is_number = |value: &String| value.starts_with(|first: char| first.is_ascii_digit());
        let is_one_kind = |one: &Condition, two: &Condition| {
            let numbers = one.values.iter().chain(&two.values).filter(|value| is_number(value)).count();
            numbers == 0 || numbers == one.values.len() + two.values.len()
        };
        self.0.iter().any(|one| other.0.iter().any(|two| one.column == two.column && is_one_kind(one, two) && !one.values.iter().any(|value| two.values.contains(value))))
    }
}

/// What a column takes without making another value of it: a longer one is cut or set to the largest, and is the value of another row then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    /// A text of so many characters.
    Letters(usize),
    /// A whole number of so many digits.
    Digits(usize),
}

impl Room {
    /// Reads the length of a text column, or the type of a number column. `None` for a type whose values are compared in another way.
    #[must_use]
    pub fn of(word: &str) -> Option<Room> {
        match word {
            "tinyint" => Some(Room::Digits(2)),
            "smallint" => Some(Room::Digits(4)),
            "mediumint" => Some(Room::Digits(6)),
            "int" => Some(Room::Digits(9)),
            "bigint" => Some(Room::Digits(MOST_DIGITS)),
            length => length.parse().ok().map(Room::Letters),
        }
    }

    fn takes(self, value: &str) -> bool {
        match self {
            Room::Letters(most) => value.len() <= most,
            Room::Digits(most) => value.len() <= most && value.bytes().all(|byte| byte.is_ascii_digit()),
        }
    }
}

impl Rows {
    /// The conditions whose values are in the database as they are written here; `None` when none is left: then it may be any row.
    #[must_use]
    pub fn that_fit(self, columns: &HashMap<String, Room>) -> Option<Rows> {
        some(self.0.into_iter().filter(|one| columns.get(&one.column).is_some_and(|room| one.values.iter().all(|value| room.takes(value)))).collect())
    }
}

/// The only rows that the question `text` about one table can give.
#[must_use]
pub fn read(text: &str) -> Option<Rows> {
    let tokens = placed(text, USUAL);
    let count = |words: &[&str]| tokens.iter().filter(|(token, _)| token.is(words)).count();
    let is_simple = count(&["SELECT"]) == 1 && count(&["JOIN", "STRAIGHT_JOIN", "UNION", "EXCEPT", "INTERSECT", "WITH"]) == 0;
    if is_simple && names_one(&tokens, "FROM", "WHERE") { where_of(text, &tokens) } else { None }
}

/// Whether one table stands between two words: `t a, t b` is a table beside itself, and a condition is about one of the two.
fn names_one(tokens: &Placed, from: &str, to: &str) -> bool {
    let place = |word: &str| tokens.iter().position(|(token, _)| token.is(&[word]));
    let part = place(from).zip(place(to)).and_then(|(from, to)| tokens.get(from..to));
    part.is_some_and(|part| !part.iter().any(|(token, _)| *token == Token::Comma))
}

/// The only rows of one table that the write `text` can touch, as they were before it and as they are after it. `unique` has the columns of the keys of
/// the table that may have a value once only, and whether a row that names none gets one that others may have too; `None` when they are not known.
#[must_use]
pub fn written(text: &str, unique: Option<&HashMap<String, bool>>) -> Option<Rows> {
    if text.len() >= LONGEST_TEXT {
        return None;
    }
    let tokens = placed(text, USUAL);
    let has = |words: &[&str]| tokens.iter().any(|(token, _)| token.is(words));
    // What a comment for the server says is not read here.
    if has(&["JOIN", "STRAIGHT_JOIN", "SELECT", "USING", "WITH", "TABLE"]) || text.contains("/*") {
        return None;
    }
    match tokens.first()?.0.word()? {
        "DELETE" if !names_one(&tokens, "DELETE", "WHERE") => None,
        "UPDATE" if !names_one(&tokens, "UPDATE", "SET") => None,
        "DELETE" => where_of(text, &tokens),
        "UPDATE" => {
            let place = |word: &str| tokens.iter().position(|(token, _)| token.is(&[word]));
            let set = tokens.get(place("SET")?..place("WHERE")?)?;
            // A row that gets another value in a column is among other rows after it.
            let is_set = |column: &str| set.iter().any(|(token, _)| matches!(token, Token::Word { text, .. } if text.eq_ignore_ascii_case(column)));
            some(where_of(text, &tokens)?.0.into_iter().filter(|one| !is_set(&one.column)).collect())
        }
        "INSERT" | "REPLACE" => inserted(text, &tokens, unique),
        _ => None,
    }
}

fn some(conditions: Vec<Condition>) -> Option<Rows> {
    (!conditions.is_empty()).then_some(Rows(conditions))
}

/// A value that two rows can be told apart by without the rules of a collation or the type of the column: a whole number, or plain letters, digits and a
/// few signs that begin with a letter or `_`. The letters that some languages take for the same (`v` and `w`, `i` and `y`) are the same here.
fn simple(text: &str, token: &Token, range: &Range<usize>) -> Option<String> {
    let part = text.get(range.clone()).filter(|_| *token == Token::Value)?;
    let inside = match part.chars().next()? {
        quote @ ('\'' | '"') => part.strip_prefix(quote)?.strip_suffix(quote)?,
        '1'..='9' => part,
        _ => return None,
    };
    let is_number = inside.len() <= MOST_DIGITS && !inside.is_empty() && inside.bytes().all(|byte| byte.is_ascii_digit()) && !inside.starts_with('0');
    let is_word = inside.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_') && inside.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_-.:/".contains(&byte));
    (inside.len() <= 191 && (is_number || is_word)).then(|| inside.to_ascii_lowercase().replace('y', "i").replace('w', "v"))
}

/// The clauses that end a `WHERE` at its own level.
static ENDS: [&str; 7] = ["GROUP", "HAVING", "ORDER", "LIMIT", "WINDOW", "RETURNING", "FOR"];

/// The conditions that every row of the statement has to meet; the ones that are not simple are left out.
fn where_of(text: &str, tokens: &Placed) -> Option<Rows> {
    let start = tokens.iter().position(|(token, _)| token.is(&["WHERE"]))? + 1;
    let mut depth = 0i32;
    let mut parts: Vec<Vec<&(Token, Range<usize>)>> = vec![Vec::new()];
    for one in &tokens[start..] {
        match &one.0 {
            Token::Open => depth += 1,
            Token::Close => depth -= 1,
            token if depth == 0 && token.is(&ENDS) => break,
            // `a = 1 OR b`, `a = 1 XOR b`, `a BETWEEN 1 AND 2`, `CASE WHEN a AND b = 1 THEN`: nothing is sure for every row.
            token if depth == 0 && token.is(&["OR", "XOR", "BETWEEN", "CASE"]) => return None,
            token if depth == 0 && token.is(&["AND"]) => {
                parts.push(Vec::new());
                continue;
            }
            // `||` and `&&`, and the `?` of a statement whose values come beside it.
            Token::Other if depth == 0 && matches!(text.get(one.1.clone()), Some("|" | "&" | ";")) => return None,
            Token::Mark => return None,
            _ => {}
        }
        if depth < 0 {
            return None;
        }
        parts.last_mut()?.push(one);
    }
    some(parts.iter().filter_map(|part| condition(text, part)).collect())
}

fn condition(text: &str, part: &[&(Token, Range<usize>)]) -> Option<Condition> {
    // `t.column` names the column of the one table there is.
    let part = if part.get(1).is_some_and(|(token, _)| *token == Token::Dot) { part.get(2..)? } else { part };
    let Token::Word { text: column, .. } = &part.first()?.0 else { return None };
    let is_sign = |at: usize, sign: &str| part.get(at).is_some_and(|(token, range)| *token == Token::Other && text.get(range.clone()) == Some(sign));
    let value = |at: usize| part.get(at).and_then(|(token, range)| simple(text, token, range));
    let values = if is_sign(1, "=") && part.len() == 3 {
        vec![value(2)?]
    } else if part.get(1)?.0.is(&["IN"]) && part.get(2)?.0 == Token::Open && part.last()?.0 == Token::Close && part.len() % 2 == 1 {
        let last = part.len() - 1;
        if last > 3 + 2 * MOST_VALUES || !(4..last).step_by(2).all(|at| part[at].0 == Token::Comma) {
            return None;
        }
        (3..last).step_by(2).map(value).collect::<Option<Vec<_>>>()?
    } else {
        return None;
    };
    Some(Condition { column: column.to_ascii_lowercase(), values })
}

/// `INSERT INTO t (a, b) VALUES ('x', 'y')`: one row with these values.
fn inserted(text: &str, tokens: &Placed, unique: Option<&HashMap<String, bool>>) -> Option<Rows> {
    let open = tokens.iter().position(|(token, _)| *token == Token::Open)?;
    let close = open + tokens[open..].iter().position(|(token, _)| *token == Token::Close)?;
    let names = &tokens[open + 1..close];
    let columns: Vec<String> = names.iter().step_by(2).map(|(token, _)| if let Token::Word { text, .. } = token { Some(text.to_ascii_lowercase()) } else { None }).collect::<Option<_>>()?;
    if !names.iter().skip(1).step_by(2).all(|(token, _)| *token == Token::Comma) || !tokens.get(close + 1)?.0.is(&["VALUES", "VALUE"]) || tokens.get(close + 2)?.0 != Token::Open {
        return None;
    }
    let mut depth = 0i32;
    let mut cells: Vec<Vec<&(Token, Range<usize>)>> = vec![Vec::new()];
    let mut rest = tokens[close + 2..].iter();
    for one in rest.by_ref() {
        match one.0 {
            Token::Open => depth += 1,
            Token::Close => depth -= 1,
            Token::Comma if depth == 1 => {
                cells.push(Vec::new());
                continue;
            }
            Token::Mark => return None,
            _ => {}
        }
        match depth {
            0 => break,
            1 if one.0 == Token::Open && cells.len() == 1 && cells[0].is_empty() => {}
            _ => cells.last_mut()?.push(one),
        }
    }
    // The list did not end, or it is a list of something else.
    if depth != 0 || cells.len() != columns.len() {
        return None;
    }
    let after: Vec<&(Token, Range<usize>)> = rest.collect();
    let conditions = columns.iter().zip(&cells).filter_map(|(column, cell)| match cell.as_slice() {
        [(token, range)] => Some(Condition { column: column.clone(), values: vec![simple(text, token, range)?] }),
        _ => None,
    });
    if after.is_empty() && tokens.first()?.0.is(&["INSERT"]) {
        return some(conditions.collect());
    }
    // It may meet a row that is there and change or replace it: that one has the same value in a key, and in no other column for sure.
    let is = |at: usize, word: &str| after.get(at).is_some_and(|(token, _)| token.is(&[word]));
    let is_on_key = after.len() > 3 && is(0, "ON") && is(1, "DUPLICATE");
    if !is_on_key && !(after.is_empty() && tokens.first()?.0.is(&["REPLACE"])) {
        return None;
    }
    let unique = unique?;
    // A key that is not named gets a value that another row may have.
    if unique.iter().any(|(name, is_shared)| *is_shared && !columns.contains(name)) {
        return None;
    }
    let mut keys = columns.iter().filter(|column| unique.contains_key(*column));
    let key = keys.next().filter(|_| keys.next().is_none())?.clone();
    // `ON DUPLICATE KEY UPDATE key = 'other'`: the row is another one after it. `key = VALUES(key)` leaves it.
    let is_key = |at: usize| after.get(at).is_some_and(|(token, _)| matches!(token, Token::Word { text, .. } if text.eq_ignore_ascii_case(&key)));
    let is_same = |at: usize| is(at + 2, "VALUES") && is_key(at + 4) && after.get(at + 5).is_some_and(|(token, _)| *token == Token::Close) && after.get(at + 6).is_none_or(|(token, _)| *token == Token::Comma);
    let is_set = |at: usize| after.get(at + 1).is_some_and(|(token, range)| *token == Token::Other && text.get(range.clone()) == Some("="));
    if (0..after.len()).any(|at| is_key(at) && is_set(at) && !is_same(at)) {
        return None;
    }
    let found = conditions.filter(|one| one.column == key).collect();
    some(found)
}

#[cfg(test)]
#[path = "rows_test.rs"]
mod tests;
