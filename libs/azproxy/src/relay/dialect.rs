//! What an app that was written for MySQL says, in the words of a server that speaks MySQL and is another program. Each kind of server
//! ([`Server`], known by what it calls itself at the sign-in) has one short table of named translations. The one of MySQL and MariaDB is
//! empty: their texts are not looked at, and every byte passes as the app sent it.
//!
//! A translation works on the tokens of a statement ([`tokens::placed`]), read as the session reads them. Nothing inside a string, a
//! comment or the value of a prepared statement changes; the one string that is read is the name of a collation right behind `COLLATE`,
//! where the grammar takes a name in quotes (`SET NAMES 'utf8mb4' COLLATE '...'` of WordPress). What is not known here passes unchanged,
//! and the app reads the error of the server.
//!
//! No translation changes what is written or who may read. A server that takes `READ ONLY` and writes all the same is not translated: there
//! the rights of the database user have to be reading alone ([`reads_alone`]).

use std::ops::Range;

use super::backend::{BindValue, RelayError};
use crate::sqlgate::tokens::{self, Rules, Token};

/// A kind of database server that speaks MySQL.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Server {
    /// MySQL and MariaDB.
    #[default]
    MySql,
    TiDb,
}

/// One translation, as `azproxy relay check` names it.
#[derive(Debug, PartialEq, Eq)]
pub struct Translation {
    pub name: &'static str,
    pub does: &'static str,
    /// What the server says to the text of the app.
    pub why: &'static str,
}

/// Seen on TiDB 7.5.8 and 8.5.8.
static TIDB: [Translation; 2] = [
    Translation { name: "collations", does: "a collation that TiDB does not know and that ignores case and accents is utf8mb4_unicode_ci", why: "error 1273: WordPress asks for utf8mb4_unicode_520_ci on every server that calls itself 5.6 or newer" },
    Translation { name: "found-rows", does: "SQL_CALC_FOUND_ROWS and the FOUND_ROWS() behind it are a second statement that counts", why: "error 1235, or a count that ends at the LIMIT: the lists of posts, users and comments have one page" },
];

impl Server {
    /// The server that calls itself `said`.
    #[must_use]
    pub fn of(said: &str) -> Server {
        if said.to_ascii_lowercase().contains("tidb") { Server::TiDb } else { Server::MySql }
    }

    #[must_use]
    pub fn translations(self) -> &'static [Translation] {
        match self {
            Server::MySql => &[],
            Server::TiDb => &TIDB,
        }
    }

    /// Whether the server refuses a write in a session that is set `READ ONLY`. TiDB says error 1235 to the setting, or with
    /// `tidb_enable_noop_functions` (which every user can switch on for himself) takes it, reports it and writes.
    #[must_use]
    pub fn keeps_read_only(self) -> bool {
        self == Server::MySql
    }
}

/// How a session reads a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    pub ansi_quotes: bool,
    pub backslash: bool,
    /// Every byte below 128 is a character of its own, as in UTF-8. In GBK it may be the second half of one, a quote or a backslash too.
    pub ascii: bool,
}

/// A session with no mode that changes how a text is read.
static PLAIN: Reading = Reading { ansi_quotes: false, backslash: true, ascii: true };

/// The question whose answer [`Reading::of`] takes.
pub static READING: &str = "SELECT @@SESSION.sql_mode, @@SESSION.character_set_client";

impl Reading {
    fn rules(self, server: Server) -> Rules {
        Rules { backslash: self.backslash, double_is_text: !self.ansi_quotes, brackets: false, tidb_comments: server == Server::TiDb }
    }

    /// The session with this sql_mode and this character set.
    #[must_use]
    pub fn of(mode: &str, charset: &str) -> Reading {
        let has = |name: &str| mode.split(',').any(|one| one.trim().eq_ignore_ascii_case(name));
        Reading { ansi_quotes: has("ANSI_QUOTES"), backslash: !has("NO_BACKSLASH_ESCAPES"), ascii: ["utf8", "utf8mb3", "utf8mb4", "latin1", "ascii", "binary"].iter().any(|one| charset.eq_ignore_ascii_case(one)) }
    }
}

/// The longest text that is translated. A longer one holds a post or a picture and passes as it is.
const MAX_TEXT: usize = 1024 * 1024;
/// The words between `SELECT` and its columns.
static MODIFIERS: [&str; 9] = ["ALL", "DISTINCT", "DISTINCTROW", "HIGH_PRIORITY", "STRAIGHT_JOIN", "SQL_SMALL_RESULT", "SQL_BIG_RESULT", "SQL_BUFFER_RESULT", "SQL_NO_CACHE"];
/// What must not run a second time only to count, or gives no rows to count.
static NOT_TWICE: [&str; 11] = ["INTO", "PROCEDURE", "GET_LOCK", "RELEASE_LOCK", "RELEASE_ALL_LOCKS", "SLEEP", "BENCHMARK", "NEXTVAL", "SETVAL", "LAST_INSERT_ID", "SQL_CALC_FOUND_ROWS"];

type Placed = [(Token, Range<usize>)];

/// The first words of statements without rows.
static WITHOUT_ROWS: [&str; 19] = [
    "ALTER", "BEGIN", "COMMIT", "CREATE", "DELETE", "DO", "DROP", "INSERT", "LOCK", "RELEASE", "REPLACE", "ROLLBACK", "SAVEPOINT", "SET", "START", "TRUNCATE", "UNLOCK", "UPDATE", "USE",
];

/// The translations of one connection of the app, which has one connection to the server.
#[derive(Debug, Default)]
pub struct Translator {
    server: Server,
    /// The statement that counts the rows of the last `SELECT SQL_CALC_FOUND_ROWS ... LIMIT ...`.
    count: Option<String>,
    /// How the session reads, as far as it is known.
    reading: Option<Reading>,
}

impl Translator {
    #[must_use]
    pub fn new(server: Server) -> Translator {
        Translator { server, ..Translator::default() }
    }

    /// The session was reset, or something that is not looked into may have changed it.
    pub fn forget(&mut self) {
        (self.count, self.reading) = (None, None);
    }

    /// The tokens of `text` as the session reads it, each with its place; `None` when nobody can say. `ask` asks the session, for a text where
    /// it matters: one with a backslash, a double quote or a letter outside ASCII.
    pub fn placed(&mut self, text: &str, ask: &mut dyn FnMut() -> Option<Reading>) -> Option<Vec<(Token, Range<usize>)>> {
        let reading = if text.bytes().any(|byte| matches!(byte, b'\\' | b'"') || !byte.is_ascii()) {
            if self.reading.is_none() {
                self.reading = ask();
            }
            self.reading.filter(|reading| reading.ascii || text.is_ascii())?
        } else {
            PLAIN
        };
        Some(tokens::placed(text, reading.rules(self.server)))
    }

    /// The text for the server in place of `text`, which is sent next; `None` when it passes as it is. `whole` is false for a statement that is
    /// only prepared: its values come later, so nothing can be counted. `ask` is the one of [`Translator::placed`].
    pub fn translate(&mut self, text: &[u8], whole: bool, ask: &mut dyn FnMut() -> Option<Reading>) -> Option<String> {
        let said = if self.server.translations().is_empty() { None } else { self.say(text, whole, ask) };
        // What a statement of these does to the session is known; any other may set something. It was read before that.
        if !begins(text, &["SELECT", "SHOW", "INSERT", "UPDATE", "DELETE", "REPLACE"]) {
            self.reading = None;
        }
        said
    }

    fn say(&mut self, text: &[u8], whole: bool, ask: &mut dyn FnMut() -> Option<Reading>) -> Option<String> {
        // It is a text with the values of the list, written for the session as it was then.
        if reads_anew(text) {
            self.count = None;
        }
        // The count belongs to the last statement with rows, as at MySQL.
        let count = if !whole || begins(text, &WITHOUT_ROWS) { None } else { self.count.take() };
        if text.len() > MAX_TEXT || !(has(text, "COLLATE") || has(text, "FOUND_ROWS")) {
            return None;
        }
        let text = std::str::from_utf8(text).ok()?;
        let placed = self.placed(text, ask)?;
        let mut edits = collations(text, &placed);
        if whole && begins(text.as_bytes(), &["SELECT"]) {
            if let Some((word, limit)) = counted(text, &placed) {
                edits.push((word.clone(), String::new()));
                self.count = limit.map(|limit| count_of(text, &edits, limit));
            } else if let Some(count) = &count {
                edits.extend(found_rows(text, &placed, count));
            }
        }
        (!edits.is_empty()).then(|| with(text, &edits, 0..text.len()))
    }
}

/// A statement of a visitor in the words of the server.
#[derive(Debug, PartialEq, Eq)]
pub struct Said {
    pub text: String,
    /// For a `SELECT SQL_CALC_FOUND_ROWS ... LIMIT ...`: the statement that counts the rows, and how many of the values it takes, from the first.
    pub count: Option<(String, usize)>,
}

/// An approved statement for a server; `None` when it passes as it is. The sessions of visitors have no mode that changes how a text is
/// read, and speak utf8mb4.
#[must_use]
pub fn of_visitor(server: Server, sql: &str) -> Option<Said> {
    if server.translations().is_empty() || !(has(sql.as_bytes(), "COLLATE") || has(sql.as_bytes(), "FOUND_ROWS")) {
        return None;
    }
    let placed = tokens::placed(sql, PLAIN.rules(server));
    let mut edits = collations(sql, &placed);
    let mut count = None;
    if let Some((word, limit)) = counted(sql, &placed) {
        edits.push((word, String::new()));
        let values = |limit: usize| placed.iter().filter(|(token, place)| *token == Token::Mark && place.end <= limit).count();
        count = limit.map(|limit| (count_of(sql, &edits, limit), values(limit)));
    }
    (!edits.is_empty()).then(|| Said { text: with(sql, &edits, 0..sql.len()), count })
}

/// The statement that counts the rows of `text`, whose `LIMIT` begins at `limit`.
fn count_of(text: &str, edits: &[(Range<usize>, String)], limit: usize) -> String {
    format!("SELECT COUNT(*) FROM ({}\n) AS azl_found", with(text, edits, 0..limit))
}

/// Whether the first word of a text is one of these; never for one that begins with a comment or a sign.
pub(super) fn begins(text: &[u8], words: &[&str]) -> bool {
    let text = text.trim_ascii_start();
    let first = &text[..text.iter().position(|byte| !byte.is_ascii_alphabetic()).unwrap_or(text.len())];
    words.iter().any(|word| first.eq_ignore_ascii_case(word.as_bytes()))
}

/// Whether the name `word`, in capitals and without its quotes, is the one of the setting `name`. A server may compare such names without
/// their accents, so a letter outside ASCII counts as any letter.
#[must_use]
pub fn names(word: &str, name: &str) -> bool {
    word.chars().count() == name.len() && word.chars().zip(name.chars()).all(|(one, other)| one == other || !one.is_ascii())
}

/// Whether the session may read a text in another way after this statement: what is a quote and what a sign before one.
fn reads_anew(text: &[u8]) -> bool {
    begins(text, &["SET"]) && ["SQL_MODE", "NAMES", "CHAR"].iter().any(|word| has(text, word))
}

/// Whether the letters of `word` are in `text` somewhere: a quick no for nearly every text. What it is there, the tokens say.
pub fn has(text: &[u8], word: &str) -> bool {
    text.windows(word.len()).any(|part| part.eq_ignore_ascii_case(word.as_bytes()))
}

/// The part `of` of `text` with `edits`, which do not overlap.
fn with(text: &str, edits: &[(Range<usize>, String)], of: Range<usize>) -> String {
    let mut edits: Vec<_> = edits.iter().filter(|(place, _)| place.start >= of.start && place.end <= of.end).collect();
    edits.sort_by_key(|(place, _)| place.start);
    let (mut out, mut at) = (String::with_capacity(of.len()), of.start);
    for (place, new) in edits {
        out.push_str(&text[at..place.start]);
        out.push_str(new);
        at = place.end;
    }
    out.push_str(&text[at..of.end]);
    out
}

/// The name that TiDB is given for the collation `name`: `None` for one that it knows, and for one that tells case or accents apart, since
/// another one would change which values are equal. One name for every table of a database, else a comparison of two columns is an error;
/// `unicode_ci` is what WordPress itself takes where the 520 one is missing, and the nearest: it ignores the same things.
#[must_use]
pub fn collation(server: Server, name: &str) -> Option<&'static str> {
    if server != Server::TiDb {
        return None;
    }
    let name = name.to_ascii_lowercase();
    let (known, own): (&[&str], _) = if name.starts_with("utf8mb4_") {
        (&["utf8mb4_general_ci", "utf8mb4_unicode_ci", "utf8mb4_0900_ai_ci"], "utf8mb4_unicode_ci")
    } else if name.starts_with("utf8_") {
        (&["utf8_general_ci", "utf8_unicode_ci"], "utf8_unicode_ci")
    } else {
        return None;
    };
    (name.ends_with("_ci") && !name.contains("_as_") && !known.contains(&name.as_str())).then_some(own)
}

/// The places of the collations that change: the name right behind `COLLATE`, with an equals sign between them or without.
fn collations(text: &str, placed: &Placed) -> Vec<(Range<usize>, String)> {
    let behind = |at: usize| {
        let sign = placed.get(at + 1).is_some_and(|(token, place)| *token == Token::Other && &text[place.clone()] == "=");
        placed.get(at + 1 + usize::from(sign))
    };
    let found = placed.iter().enumerate().filter(|(_, (token, _))| token.is(&["COLLATE"])).filter_map(|(at, _)| behind(at));
    found
        .filter_map(|(token, place)| {
            let quoted = match token {
                Token::Word { quoted, .. } => *quoted,
                Token::Value => !text[place.clone()].starts_with(|c: char| c.is_ascii_digit()),
                _ => return None,
            };
            let name = if quoted { place.start + 1..place.end.checked_sub(1)? } else { place.clone() };
            let new = collation(Server::TiDb, text.get(name.clone())?)?;
            Some((name, new.to_string()))
        })
        .collect()
}

/// For a `SELECT SQL_CALC_FOUND_ROWS`: the place of the word, and where its `LIMIT` begins; without one the server's own count is right.
/// `None` for every other statement, and for one that cannot simply run a second time.
fn counted(text: &str, placed: &Placed) -> Option<(Range<usize>, Option<usize>)> {
    placed.first().filter(|(token, _)| token.is(&["SELECT"]))?;
    let last = placed.iter().skip(1).position(|(token, _)| !token.is(&MODIFIERS))? + 1;
    let (word, place) = &placed[last];
    if !word.is(&["SQL_CALC_FOUND_ROWS"]) {
        return None;
    }
    let rest = &placed[last + 1..];
    let twice = |pair: &Placed| &text[pair[0].1.start..pair[1].1.end] == ":=" || (pair[0].0.is(&["NEXT"]) && pair[1].0.is(&["VALUE"]));
    if rest.windows(2).any(twice) || rest.iter().any(|(token, _)| token.is(&NOT_TWICE)) {
        return None;
    }
    let (mut depth, mut limit) = (0usize, None);
    for (at, (token, _)) in rest.iter().enumerate() {
        match token {
            Token::Open => depth += 1,
            Token::Close => depth = depth.checked_sub(1)?,
            _ if depth == 0 && token.is(&["LIMIT"]) => limit = Some(at),
            _ => {}
        }
    }
    let Some(limit) = limit else { return (depth == 0).then(|| (place.clone(), None)) };
    // Behind the numbers nothing may follow that the count would lose (`FOR UPDATE`).
    let end = rest[limit + 1..].iter().all(|(token, place)| matches!(token, Token::Value | Token::Mark | Token::Comma) || token.is(&["OFFSET"]) || &text[place.clone()] == ";");
    (depth == 0 && end).then(|| (place.clone(), Some(rest[limit].1.start)))
}

/// Each `FOUND_ROWS()` of a `SELECT` as the count in its place. One that is a column of the answer keeps its name.
fn found_rows(text: &str, placed: &Placed, count: &str) -> Vec<(Range<usize>, String)> {
    let token = |at: usize| placed.get(at).map(|(token, _)| token);
    let calls = (1..placed.len()).filter(|at| placed[*at].0.is(&["FOUND_ROWS"]) && token(at + 1) == Some(&Token::Open) && token(at + 2) == Some(&Token::Close));
    calls
        .map(|at| {
            let ends = placed.get(at + 3).is_none_or(|(token, place)| *token == Token::Comma || &text[place.clone()] == ";");
            let column = placed[at - 1].0.is(&["SELECT"]) && ends;
            (placed[at].1.start..placed[at + 2].1.end, format!("({count}){}", if column { " AS `FOUND_ROWS()`" } else { "" }))
        })
        .collect()
}

/// What the lines of `SHOW GRANTS` say about writing.
#[derive(Debug, PartialEq, Eq)]
pub enum Rights {
    /// Reading alone, with these roles, whose rights have to be asked for: one that is not switched on is only named.
    Reads(Vec<String>),
    /// This line, or one that is not understood.
    More(String),
}

/// Whether the rights in the lines of `SHOW GRANTS` are reading alone. Everything that is not known counts as more.
#[must_use]
pub fn reads_alone(grants: &[String]) -> Rights {
    static READING_ALONE: [&str; 5] = ["USAGE", "SELECT", "SHOW", "VIEW", "DATABASES"];
    let mut roles = Vec::new();
    for line in grants {
        let placed = tokens::placed(line, Rules { backslash: false, double_is_text: true, brackets: false, tidb_comments: false });
        let word = |words: &[&str]| placed.iter().position(|(token, _)| token.is(words));
        // Without the name of the user, which is nobody's business.
        let named = word(&["TO"]).map_or(line.as_str(), |to| &line[..placed[to].1.start]);
        let more = || Rights::More(named.chars().filter(|c| !c.is_control()).take(120).collect::<String>().trim_end().to_string());
        let (Some(0), Some(to)) = (word(&["GRANT"]), word(&["TO"])) else { return more() };
        let Some(on) = word(&["ON"]).filter(|on| *on < to) else {
            // `GRANT 'role'@'%' TO 'user'@'%'`: names in quotes and the signs between them.
            let names = placed[1..to].iter().all(|(token, place)| matches!(token, Token::Value | Token::Word { quoted: true, .. } | Token::Comma) || &line[place.clone()] == "@");
            if !names || to < 2 {
                return more();
            }
            roles.push(line[placed[1].1.start..placed[to - 1].1.end].to_string());
            continue;
        };
        // `SELECT (a, b)` names columns: what is in parentheses is no right.
        let mut depth = 0usize;
        let known = placed[1..on].iter().all(|(token, _)| {
            match token {
                Token::Open => depth += 1,
                Token::Close => depth = depth.saturating_sub(1),
                _ if depth == 0 => return token.is(&READING_ALONE) || *token == Token::Comma,
                _ => {}
            }
            true
        });
        // `WITH GRANT OPTION` hands rights on.
        if !known || depth > 0 || placed[to..].iter().any(|(token, _)| token.is(&["WITH"])) {
            return more();
        }
    }
    if grants.is_empty() { Rights::More("no rights are named".to_string()) } else { Rights::Reads(roles) }
}

/// The texts of an answer.
///
/// # Errors
///
/// [`RelayError::BadConfig`] for a cell that is no text. It is never left out: the app chooses the character set of its session, and the name
/// of a database that is not UTF-8 there would take the line with the right to write out of the list.
pub fn lines(rows: &[Vec<BindValue>]) -> Result<Vec<String>, RelayError> {
    let text = |cell: &BindValue| if let BindValue::Text(text) = cell { Some(text.clone()) } else { None };
    rows.iter().flatten().map(text).collect::<Option<Vec<String>>>().ok_or_else(|| RelayError::BadConfig("the rights of the database user cannot be read as text: give it SELECT alone, on a database with an ASCII name".to_string()))
}

/// Asks a server that does not keep `READ ONLY` whether its user may only read; `ask` gives the lines of the answer to a question.
///
/// # Errors
///
/// [`RelayError::BadConfig`] with one sentence for a user who may do more; the error of the server.
pub fn only_reads(ask: &mut dyn FnMut(&str) -> Result<Vec<String>, RelayError>) -> Result<(), RelayError> {
    let more = |has: &str| Err(RelayError::BadConfig(format!("TiDB does not refuse a write in a read-only session, so read-only access and statements of visitors need a database user with SELECT alone; this one has: {has}")));
    let roles = match reads_alone(&ask("SHOW GRANTS")?) {
        Rights::Reads(roles) if roles.is_empty() => return Ok(()),
        Rights::Reads(roles) => roles,
        Rights::More(has) => return more(&has),
    };
    // The app can switch on every role it has.
    match reads_alone(&ask(&format!("SHOW GRANTS FOR CURRENT_USER() USING {}", roles.join(", ")))?) {
        Rights::Reads(again) if again.iter().all(|role| roles.contains(role)) => Ok(()),
        Rights::Reads(_) => more("a role inside a role"),
        Rights::More(has) => more(&has),
    }
}

#[cfg(test)]
#[path = "dialect_test.rs"]
mod tests;
