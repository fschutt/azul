//! What a statement of the app does, as far as the kept answers care: whether its answer may be kept, and whether it leaves something behind in
//! its connection.
//!
//! **In doubt an answer is not kept.** A function that is not in the list of the ones that give the same for the same rows may read a clock, a
//! dice or a table of its own, so a statement with one is only passed on. So is one that asks for no memory (`SQL_NO_CACHE`), and one with a
//! comment which only some servers run. What a statement may set of its connection is a list as well: everything else belongs to a connection
//! that has an answer kept for nobody.

use std::ops::Range;

use crate::sqlgate::{
    resultcache::{tables_in, Tables},
    tokens::{placed, verb, Rules, Token},
};

/// How MySQL reads a text when nobody set anything.
pub(super) static USUAL: Rules = Rules { backslash: true, double_is_text: true, brackets: false, tidb_comments: true };
/// The longest text whose answer is kept.
const MOST_TEXT: usize = 64 * 1024;

/// What a statement does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Does {
    /// It reads, and its answer may be kept. The names of the tables are in small letters; there are none for a question about the server alone
    /// (`SELECT @@SESSION.sql_mode`). `counts`: with `SQL_CALC_FOUND_ROWS`, and the app asks for the count next.
    Reads { tables: Vec<String>, counts: bool },
    /// `SELECT FOUND_ROWS()`: the count that belongs to the statement before it.
    FoundRows,
    /// It sets something of the connection that can be said again on another one.
    Sets,
    /// It goes to the database, and the connection is as before.
    Passes,
    /// A transaction begins: until it ends each statement goes to this connection.
    Begins,
    /// `COMMIT` or `ROLLBACK`: the connection is as before the transaction.
    Ends,
    /// From now on the connection may have something of its own that no other has: a lock, a variable, a table for the time being.
    Own,
}

/// The functions that give the same for the same values, and the words that a `(` follows without a call.
static KNOWN: &[&str] = &[
    // Not calls.
    "SELECT", "FROM", "JOIN", "ON", "USING", "WHERE", "AND", "OR", "NOT", "XOR", "IN", "EXISTS", "ANY", "ALL", "SOME", "AS", "BY", "HAVING", "UNION", "EXCEPT", "INTERSECT", "WHEN", "THEN", "ELSE", "CASE", "BETWEEN", "LIKE", "REGEXP",
    "RLIKE", "IS", "INTERVAL", "DISTINCT", "OVER", "PARTITION", "INDEX", "KEY", "VALUES", "MATCH", "AGAINST", "LIMIT", "OFFSET", "DIV", "MOD", "BINARY", "WITH", "RECURSIVE",
    // Types.
    "CHAR", "VARCHAR", "DECIMAL", "SIGNED", "UNSIGNED", "DATETIME", "FLOAT", "DOUBLE",
    // Over rows.
    "COUNT", "SUM", "MIN", "MAX", "AVG", "GROUP_CONCAT", "BIT_AND", "BIT_OR", "BIT_XOR", "STD", "STDDEV", "STDDEV_POP", "STDDEV_SAMP", "VARIANCE", "VAR_POP", "VAR_SAMP", "ANY_VALUE", "ROW_NUMBER", "RANK", "DENSE_RANK", "NTILE", "LAG",
    "LEAD", "FIRST_VALUE", "LAST_VALUE", "NTH_VALUE", "PERCENT_RANK", "CUME_DIST",
    // Texts.
    "CONCAT", "CONCAT_WS", "LOWER", "LCASE", "UPPER", "UCASE", "LEFT", "RIGHT", "SUBSTRING", "SUBSTR", "SUBSTRING_INDEX", "MID", "LENGTH", "OCTET_LENGTH", "CHAR_LENGTH", "CHARACTER_LENGTH", "TRIM", "LTRIM", "RTRIM", "REPLACE", "INSTR", "LOCATE",
    "POSITION", "FIND_IN_SET", "FIELD", "ELT", "LPAD", "RPAD", "REPEAT", "REVERSE", "SPACE", "STRCMP", "SOUNDEX", "ASCII", "ORD", "HEX", "UNHEX", "MD5", "SHA", "SHA1", "SHA2", "CRC32", "QUOTE", "INSERT", "FORMAT", "TO_BASE64", "FROM_BASE64",
    // Values.
    "IF", "IFNULL", "NULLIF", "COALESCE", "CAST", "CONVERT", "GREATEST", "LEAST", "ISNULL", "INET_ATON", "INET_NTOA",
    // Numbers.
    "ABS", "ROUND", "CEIL", "CEILING", "FLOOR", "POW", "POWER", "SQRT", "SIGN", "TRUNCATE", "LOG", "LN", "EXP", "RADIANS", "DEGREES", "SIN", "COS", "ACOS", "ATAN", "PI", "BIT_COUNT",
    // Dates that are given.
    "DATE", "TIME", "TIMESTAMP", "YEAR", "MONTH", "MONTHNAME", "DAY", "DAYNAME", "DAYOFMONTH", "DAYOFWEEK", "DAYOFYEAR", "WEEK", "WEEKDAY", "HOUR", "MINUTE", "SECOND", "QUARTER", "DATE_FORMAT", "DATE_ADD", "DATE_SUB", "ADDDATE", "SUBDATE",
    "DATEDIFF", "TIMEDIFF", "TIMESTAMPDIFF", "TIMESTAMPADD", "STR_TO_DATE", "FROM_UNIXTIME", "FROM_DAYS", "TO_DAYS", "TO_SECONDS", "EXTRACT", "LAST_DAY", "MAKEDATE", "YEARWEEK", "WEEKOFYEAR",
    // Objects.
    "JSON_EXTRACT", "JSON_UNQUOTE", "JSON_VALUE", "JSON_CONTAINS", "JSON_LENGTH", "JSON_KEYS", "JSON_VALID", "JSON_SEARCH",
];
/// Words that need no `(` to give something else each time, or that do more than read.
static NEVER: &[&str] = &[
    "CURRENT_TIMESTAMP", "CURRENT_DATE", "CURRENT_TIME", "LOCALTIME", "LOCALTIMESTAMP", "CURRENT_USER", "UTC_DATE", "UTC_TIME", "UTC_TIMESTAMP", "PROCEDURE", "SQL_NO_CACHE", "FOR", "INFORMATION_SCHEMA", "PERFORMANCE_SCHEMA", "MYSQL", "SYS",
];
/// Settings of the server and of the connection that a program asks for at its start.
static SETTINGS: &[&str] = &[
    "SQL_MODE", "VERSION", "VERSION_COMMENT", "CHARACTER_SET_CLIENT", "CHARACTER_SET_CONNECTION", "CHARACTER_SET_RESULTS", "CHARACTER_SET_DATABASE", "CHARACTER_SET_SERVER", "COLLATION_CONNECTION", "COLLATION_DATABASE", "COLLATION_SERVER",
    "MAX_ALLOWED_PACKET", "LOWER_CASE_TABLE_NAMES", "TIME_ZONE", "SYSTEM_TIME_ZONE", "WAIT_TIMEOUT",
];
/// What a connection may set and still get kept answers: it is a part of the key.
static MAY_SET: &[&str] = &["SQL_MODE", "TIME_ZONE", "COLLATION_CONNECTION", "CHARACTER_SET_CLIENT", "CHARACTER_SET_CONNECTION", "CHARACTER_SET_RESULTS", "GROUP_CONCAT_MAX_LEN", "SQL_BIG_SELECTS", "WAIT_TIMEOUT"];
/// The character sets in which no letter can be half a quote.
static CHARSETS: &[&str] = &["UTF8", "UTF8MB3", "UTF8MB4", "LATIN1", "ASCII", "BINARY", "DEFAULT"];
/// Modes in which a text is read in another way.
static OTHER_READING: &[&str] = &["ANSI", "NO_BACKSLASH_ESCAPES", "ORACLE", "MSSQL", "DB2", "POSTGRESQL", "MAXDB", "PIPES_AS_CONCAT", "IGNORE_SPACE"];

type Placed = [(Token, Range<usize>)];

fn sign_at(text: &str, one: &(Token, Range<usize>), sign: &str) -> bool {
    one.0 == Token::Other && text.get(one.1.clone()) == Some(sign)
}

/// Whether the text names a variable of the connection (`@x`); `@@x` is a setting.
fn has_variable(text: &str, tokens: &Placed) -> bool {
    tokens.iter().enumerate().any(|(at, one)| sign_at(text, one, "@") && !tokens.get(at + 1).is_some_and(|next| sign_at(text, next, "@")) && !at.checked_sub(1).and_then(|at| tokens.get(at)).is_some_and(|before| sign_at(text, before, "@")))
}

/// What `text` does.
#[must_use]
pub fn does(text: &str) -> Does {
    let tokens = placed(text, USUAL);
    let plain: Vec<Token> = tokens.iter().map(|(token, _)| token.clone()).collect();
    let runs_comments = ["/*!", "/*M!", "/*T!", "/*+"].iter().any(|comment| text.contains(comment));
    match verb(&plain) {
        "SELECT" => select(text, &tokens, &plain, runs_comments),
        "INSERT" | "REPLACE" | "UPDATE" | "DELETE" if !runs_comments && !has_variable(text, &tokens) => Does::Passes,
        "SET" if !runs_comments && is_plain_set(text, &tokens) => Does::Sets,
        "START" if plain.len() == 2 && plain[1].is(&["TRANSACTION"]) => Does::Begins,
        "BEGIN" | "COMMIT" | "ROLLBACK" if plain.len() == 1 || (plain.len() == 2 && plain[1].is(&["WORK"])) => if plain[0].is(&["BEGIN"]) { Does::Begins } else { Does::Ends },
        "SHOW" | "DESCRIBE" | "DESC" | "EXPLAIN" if !runs_comments && !has_variable(text, &tokens) => Does::Passes,
        _ => Does::Own,
    }
}

fn select(text: &str, tokens: &Placed, plain: &[Token], runs_comments: bool) -> Does {
    if plain.len() == 4 && plain[1].is(&["FOUND_ROWS"]) && plain[2] == Token::Open && plain[3] == Token::Close {
        return Does::FoundRows;
    }
    let has = |words: &[&str]| plain.iter().any(|token| token.is(words));
    // A lock with a name, and a variable that is set, stay in the connection; the lock of a row (`FOR UPDATE`) ends with its transaction. The count of
    // rows belongs to a statement that may not have gone there.
    if has_variable(text, tokens) || has(&["GET_LOCK", "RELEASE_LOCK", "INTO", "FOUND_ROWS", "ROW_COUNT"]) {
        return Does::Own;
    }
    // A comment that the server reads can set something too (`/*+ SET_VAR(...) */`).
    if runs_comments {
        return Does::Own;
    }
    if text.len() > MOST_TEXT {
        return Does::Passes;
    }
    if is_about_the_server(text, tokens, plain) {
        return Does::Reads { tables: Vec::new(), counts: false };
    }
    // Any other setting may be a number of the connection (`@@last_insert_id`) or the clock.
    if tokens.iter().any(|one| sign_at(text, one, "@")) {
        return Does::Passes;
    }
    // `FOR UPDATE` is in NEVER.
    let locks = has(&["LOCK"]) && has(&["SHARE"]);
    let never = locks || plain.iter().any(|token| matches!(token, Token::Word { text, .. } if NEVER.contains(&text.as_str())));
    let calls_unknown = plain.windows(2).any(|pair| {
        pair[1] == Token::Open
            && match &pair[0] {
                // A name in quotes with a `(` behind it is a call as well, of whatever somebody made.
                Token::Word { quoted: true, .. } => true,
                Token::Word { text, .. } => !KNOWN.contains(&text.as_str()) && !is_time_of_a_value(plain, text),
                _ => false,
            }
    });
    match tables_in(plain) {
        Tables::Known(tables) if !calls_unknown && !never => Does::Reads { tables, counts: has(&["SQL_CALC_FOUND_ROWS"]) },
        _ => Does::Passes,
    }
}

/// `UNIX_TIMESTAMP(post_date)` is a value like any other; without one in it, it is the clock.
fn is_time_of_a_value(plain: &[Token], word: &str) -> bool {
    word == "UNIX_TIMESTAMP" && plain.windows(3).filter(|three| three[0].is(&["UNIX_TIMESTAMP"])).all(|three| three[1] == Token::Open && three[2] != Token::Close)
}

/// `SELECT @@SESSION.sql_mode`, `SELECT VERSION()`: about the server and the settings of the connection, which are part of the key.
fn is_about_the_server(text: &str, tokens: &Placed, plain: &[Token]) -> bool {
    let words_fit = plain[1..].iter().all(|token| match token {
        Token::Word { text, quoted: false } => SETTINGS.contains(&text.as_str()) || ["SESSION", "GLOBAL", "AS", "DATABASE", "SCHEMA"].contains(&text.as_str()),
        Token::Comma | Token::Dot | Token::Open | Token::Close | Token::Other => true,
        _ => false,
    });
    let signs_fit = tokens.iter().filter(|(token, _)| *token == Token::Other).all(|one| sign_at(text, one, "@"));
    // Any `(` stands behind VERSION, DATABASE or SCHEMA and has nothing in it.
    let calls_fit = plain.windows(2).all(|pair| (pair[1] != Token::Open || pair[0].is(&["VERSION", "DATABASE", "SCHEMA"])) && (pair[0] != Token::Open || pair[1] == Token::Close));
    plain.len() > 1 && words_fit && signs_fit && calls_fit
}

/// Whether a `SET` changes only settings of [`MAY_SET`] or the character set, to values that are written there.
fn is_plain_set(text: &str, tokens: &Placed) -> bool {
    let upper = text.to_ascii_uppercase();
    if has_variable(text, tokens) || tokens.iter().any(|(token, _)| *token == Token::Open) || OTHER_READING.iter().any(|word| upper.contains(word)) {
        return false;
    }
    let mut rest = &tokens[1..];
    while let Some(first) = rest.first() {
        // `SESSION x`, `LOCAL x`, `@@x`, `@@SESSION.x`.
        if first.0.is(&["SESSION", "LOCAL"]) || first.0 == Token::Dot || sign_at(text, first, "@") {
            rest = &rest[1..];
            continue;
        }
        let end = rest.iter().position(|(token, _)| *token == Token::Comma).unwrap_or(rest.len());
        let (one, after) = rest.split_at(end);
        if one.is_empty() {
            return false;
        }
        let names = one[0].0.is(&["NAMES", "CHARSET"]) || (one[0].0.is(&["CHARACTER"]) && one.get(1).is_some_and(|(token, _)| token.is(&["SET"])));
        let charset = |one: &Placed| {
            one.iter().filter_map(|(_, range)| text.get(range.clone())).any(|part| CHARSETS.iter().any(|name| part.trim_matches(['\'', '"', '`']).eq_ignore_ascii_case(name)))
        };
        let fits = if names {
            charset(one)
        } else {
            one[0].0.is(MAY_SET) && one.get(1).is_some_and(|next| sign_at(text, next, "=")) && one.len() == 3 && (!one[0].0.word().is_some_and(|name| name.starts_with("CHARACTER")) || charset(&one[2..]))
        };
        if !fits {
            return false;
        }
        rest = after.get(1..).unwrap_or(&[]);
    }
    tokens.len() > 1
}

#[cfg(test)]
#[path = "judge_test.rs"]
mod tests;
