//! What a database driver says before the first statement of the page: `SET NAMES`, `sql_mode`, `SELECT @@version`. It is a closed list that
//! is answered here and never reaches the database, where every statement runs on a session that the relay has set already.
//!
//! The reader is a small one for these texts alone. A text that it does not know is `None`, and the caller refuses it or looks for it in
//! the approved ones: nothing that is read here in a wrong way can run anything.

/// What the server of a visitor calls itself.
pub static VERSION: &str = "8.0.36-azproxy";

/// The variables a visitor may set (without any effect) and read, with what they say.
static VARIABLES: &[(&str, &str)] = &[
    ("auto_increment_increment", "1"),
    ("autocommit", "1"),
    ("character_set_client", "utf8mb4"),
    ("character_set_connection", "utf8mb4"),
    ("character_set_database", "utf8mb4"),
    ("character_set_results", "utf8mb4"),
    ("character_set_server", "utf8mb4"),
    ("collation_connection", "utf8mb4_unicode_ci"),
    ("collation_database", "utf8mb4_unicode_ci"),
    ("collation_server", "utf8mb4_unicode_ci"),
    ("foreign_key_checks", "1"),
    ("group_concat_max_len", "1024"),
    ("innodb_lock_wait_timeout", "50"),
    ("interactive_timeout", "28800"),
    ("lc_time_names", "en_US"),
    ("license", "GPL"),
    ("lower_case_table_names", "0"),
    ("max_allowed_packet", "262144"),
    ("max_execution_time", "0"),
    ("max_statement_time", "0"),
    ("net_read_timeout", "30"),
    ("net_write_timeout", "60"),
    ("protocol_version", "10"),
    ("query_cache_type", "OFF"),
    ("sql_mode", "STRICT_TRANS_TABLES,NO_ENGINE_SUBSTITUTION"),
    ("sql_notes", "1"),
    ("sql_quote_show_create", "1"),
    ("sql_safe_updates", "0"),
    ("sql_warnings", "0"),
    ("system_time_zone", "UTC"),
    ("time_zone", "SYSTEM"),
    ("transaction_isolation", "REPEATABLE-READ"),
    ("tx_isolation", "REPEATABLE-READ"),
    ("tx_read_only", "0"),
    ("unique_checks", "1"),
    ("version", VERSION),
    ("version_comment", "azproxy"),
    ("wait_timeout", "300"),
];

/// What the connection knows about itself.
#[derive(Clone, Debug, Default)]
pub struct About {
    pub number: u32,
    pub database: String,
    pub last_insert_id: u64,
    pub affected: i64,
    /// `FOUND_ROWS()` of the last read; `None` when it cannot be said.
    pub found_rows: Option<u64>,
    /// The warnings of the last statement: number and text.
    pub warnings: Vec<(u16, String)>,
}

/// The answer to one of these texts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Own {
    /// A setting: nothing to do.
    Fine,
    /// Names of columns, and rows of texts.
    Rows(Vec<String>, Vec<Vec<Option<String>>>),
    Begin,
    Commit,
    Rollback,
    /// The text is known and the answer would be wrong.
    Cannot(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token<'a> {
    /// A word with its `@`, `.` and `_`, as it was written.
    Word(&'a str),
    /// A text in quotes, without them.
    Text(&'a str),
    Mark(u8),
}

impl Token<'_> {
    fn is(&self, word: &str) -> bool {
        matches!(self, Token::Word(have) if have.eq_ignore_ascii_case(word))
    }
}

/// The most tokens of a text of this kind.
const MOST_TOKENS: usize = 200;

/// The tokens of a text, each with where it begins and ends; `None` for a text that is not a simple one.
fn read(text: &str) -> Option<Vec<(Token<'_>, usize, usize)>> {
    let bytes = text.as_bytes();
    let (mut at, mut out) = (0, Vec::new());
    while let Some(byte) = bytes.get(at) {
        if out.len() >= MOST_TOKENS {
            return None;
        }
        let from = at;
        match byte {
            b' ' | b'\t' | b'\r' | b'\n' => {
                at += 1;
                continue;
            }
            b'\'' | b'"' | b'`' => {
                let end = bytes[at + 1..].iter().position(|one| one == byte)? + at + 1;
                let inside = &text[at + 1..end];
                // Escapes and doubled quotes are not in these texts.
                if inside.contains('\\') || bytes.get(end + 1) == Some(byte) {
                    return None;
                }
                at = end + 1;
                out.push((Token::Text(inside), from, at));
            }
            b'@' | b'_' | b'.' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => {
                while bytes.get(at).is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'@' | b'_' | b'.')) {
                    at += 1;
                }
                out.push((Token::Word(&text[from..at]), from, at));
            }
            b',' | b'(' | b')' | b'=' | b':' | b';' | b'-' | b'+' | b'%' => {
                at += 1;
                out.push((Token::Mark(*byte), from, at));
            }
            _ => return None,
        }
    }
    while out.last().is_some_and(|(token, _, _)| *token == Token::Mark(b';')) {
        out.pop();
    }
    if out.iter().any(|(token, _, _)| *token == Token::Mark(b';')) { None } else { Some(out) }
}

/// The name of a variable without `@@` and its scope, in small letters.
fn variable(word: &str) -> Option<String> {
    let name = word.strip_prefix("@@").unwrap_or(word).to_ascii_lowercase();
    let name = ["session.", "global.", "local."].iter().find_map(|scope| name.strip_prefix(scope)).unwrap_or(&name).to_string();
    (!name.contains(['@', '.'])).then_some(name)
}

fn value_of(name: &str) -> Option<&'static str> {
    VARIABLES.iter().find(|(have, _)| *have == name).map(|(_, value)| *value)
}

/// `SET a, b, c`: each part is a setting of the list. Their values are not looked at, except the one of `autocommit`.
fn set(tokens: &[Token<'_>]) -> Option<Own> {
    let (mut depth, mut parts, mut now) = (0i32, Vec::new(), Vec::new());
    for token in tokens {
        match token {
            Token::Mark(b'(') => depth += 1,
            Token::Mark(b')') => depth -= 1,
            Token::Mark(b',') if depth == 0 => {
                parts.push(std::mem::take(&mut now));
                continue;
            }
            _ => {}
        }
        now.push(token);
    }
    parts.push(now);
    let mut own = Own::Fine;
    for part in parts {
        let part = match part.split_first() {
            Some((first, rest)) if (first.is("SESSION") || first.is("LOCAL")) && !rest.is_empty() => rest.to_vec(),
            _ => part,
        };
        let good = match part.as_slice() {
            [names, _] if names.is("NAMES") || names.is("CHARSET") => true,
            [names, _, collate, _] if names.is("NAMES") && collate.is("COLLATE") => true,
            [character, set, _] if character.is("CHARACTER") && set.is("SET") => true,
            [transaction, isolation, level, ..] if transaction.is("TRANSACTION") && isolation.is("ISOLATION") && level.is("LEVEL") => true,
            [Token::Word(name), rest @ ..] => {
                let value = match rest {
                    [Token::Mark(b'='), value @ ..] | [Token::Mark(b':'), Token::Mark(b'='), value @ ..] if !value.is_empty() => value,
                    _ => return None,
                };
                let name = variable(name)?;
                if name == "autocommit" {
                    // Switched on it ends a transaction, as MySQL does.
                    let on = value.len() == 1 && ["1", "ON", "TRUE", "DEFAULT"].iter().any(|word| value[0].is(word));
                    own = if on { Own::Commit } else { Own::Cannot("each statement is saved by itself here: use START TRANSACTION") };
                }
                value_of(&name).is_some()
            }
            _ => false,
        };
        if !good {
            return None;
        }
    }
    Some(own)
}

/// One part of a `SELECT` of this list.
fn part(tokens: &[Token<'_>], about: &About) -> Option<Result<Option<String>, &'static str>> {
    let some = |text: String| Some(Ok(Some(text)));
    match tokens {
        [Token::Word(word)] if word.starts_with("@@") => some(value_of(&variable(word)?)?.to_string()),
        [Token::Word(word)] if word.len() < 10 && word.bytes().all(|byte| byte.is_ascii_digit()) => some((*word).to_string()),
        [Token::Word(name), Token::Mark(b'('), Token::Mark(b')')] => match name.to_ascii_uppercase().as_str() {
            "VERSION" => some(VERSION.to_string()),
            "DATABASE" | "SCHEMA" => some(about.database.clone()),
            "USER" | "CURRENT_USER" | "SESSION_USER" => some("visitor@%".to_string()),
            "CONNECTION_ID" => some(about.number.to_string()),
            "LAST_INSERT_ID" => some(about.last_insert_id.to_string()),
            "ROW_COUNT" => some(about.affected.to_string()),
            "FOUND_ROWS" => match about.found_rows {
                Some(count) => some(count.to_string()),
                None => Some(Err("the number of rows without LIMIT is not known here")),
            },
            _ => None,
        },
        _ => None,
    }
}

/// `SELECT a, b LIMIT 1`, where each part is one of the list.
fn select(text: &str, tokens: &[(Token<'_>, usize, usize)], about: &About) -> Option<Own> {
    let tokens = match tokens {
        [rest @ .., (limit, _, _), (Token::Word("1"), _, _)] if limit.is("LIMIT") => rest,
        all => all,
    };
    let (mut names, mut row) = (Vec::new(), Vec::new());
    for one in tokens.split(|(token, _, _)| *token == Token::Mark(b',')) {
        let (from, to) = (one.first()?.1, one.last()?.2);
        let bare: Vec<Token<'_>> = one.iter().map(|(token, _, _)| token.clone()).collect();
        let (bare, name) = match bare.as_slice() {
            [rest @ .., word, Token::Word(name) | Token::Text(name)] if word.is("AS") => (rest.to_vec(), (*name).to_string()),
            all => (all.to_vec(), text[from..to].to_string()),
        };
        match part(&bare, about)? {
            Ok(value) => row.push(value),
            Err(why) => return Some(Own::Cannot(why)),
        }
        names.push(name);
    }
    Some(Own::Rows(names, vec![row]))
}

/// The answer to `text`, when it is one of the closed list.
#[must_use]
pub fn answer(text: &str, about: &About) -> Option<Own> {
    if text.len() > 4_096 {
        return None;
    }
    let placed = read(text)?;
    let tokens: Vec<Token<'_>> = placed.iter().map(|(token, _, _)| token.clone()).collect();
    let (first, rest) = tokens.split_first()?;
    let words = |list: &[&str]| tokens.len() == list.len() && tokens.iter().zip(list).all(|(token, word)| token.is(word));
    if first.is("SET") {
        return set(rest);
    }
    if first.is("SELECT") {
        return select(text, &placed[1..], about);
    }
    if words(&["BEGIN"]) || words(&["BEGIN", "WORK"]) || (tokens.len() >= 2 && first.is("START") && rest[0].is("TRANSACTION")) {
        return Some(Own::Begin);
    }
    if words(&["COMMIT"]) || words(&["COMMIT", "WORK"]) {
        return Some(Own::Commit);
    }
    if words(&["ROLLBACK"]) || words(&["ROLLBACK", "WORK"]) {
        return Some(Own::Rollback);
    }
    if words(&["SHOW", "WARNINGS"]) || words(&["SHOW", "ERRORS"]) {
        let rows = about.warnings.iter().map(|(number, text)| vec![Some("Warning".to_string()), Some(number.to_string()), Some(text.clone())]).collect();
        return Some(Own::Rows(["Level", "Code", "Message"].map(str::to_string).to_vec(), rows));
    }
    let tail = if rest.first().is_some_and(|word| word.is("SESSION") || word.is("GLOBAL")) { &rest[1..] } else { rest };
    if let (true, [variables, like, Token::Text(name)]) = (first.is("SHOW"), tail) {
        if variables.is("VARIABLES") && like.is("LIKE") {
            let name = name.to_ascii_lowercase().replace("\\_", "_");
            let fits = |have: &str| name.strip_suffix('%').map_or(have == name, |start| have.starts_with(start));
            let rows = VARIABLES.iter().filter(|(have, _)| fits(have)).map(|(have, value)| vec![Some((*have).to_string()), Some((*value).to_string())]).collect();
            return Some(Own::Rows(["Variable_name", "Value"].map(str::to_string).to_vec(), rows));
        }
    }
    None
}

#[cfg(test)]
#[path = "settings_test.rs"]
mod tests;
