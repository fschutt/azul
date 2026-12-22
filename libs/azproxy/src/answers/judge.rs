//! What a statement of the app does, as far as the kept answers care: whether its answer may be kept, which tables it reads or writes, and
//! whether it leaves something behind in its connection.
//!
//! **In doubt an answer is not kept.** A function that is not in the list of the ones that give the same for the same rows may read a clock, a
//! dice or a table of its own, so a statement with one is only passed on. So is one that locks, that asks for no memory (`SQL_NO_CACHE`), that
//! uses a variable of the connection, that has a comment which only some servers run, or that reads tables of persons ([`is_of_persons`]).
//!
//! The text is read as MySQL reads it in its usual mode. A connection that sets another one (`ANSI_QUOTES`, `NO_BACKSLASH_ESCAPES`, a
//! character set in which a quote can be half a letter) keeps nothing ([`is_plain_session`]).

use std::ops::Range;

use crate::sqlgate::{
    resultcache::{tables_of, Tables},
    tokens::{placed, verb, Rules, Token},
};

/// How MySQL reads a text when nobody set anything.
static USUAL: Rules = Rules { backslash: true, double_is_text: true, brackets: false, tidb_comments: true };
/// The longest text whose answer is kept.
pub const MOST_TEXT: usize = 64 * 1024;

/// What a statement does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Does {
    /// It reads, and its answer may be kept.
    Reads(Reads),
    /// It reads and is not kept: these tables, or nobody knows which.
    Looks(Tables),
    /// `SELECT FOUND_ROWS()`: the count that belongs to the statement before it.
    FoundRows,
    /// It sets something of the connection that can be said again on another one.
    Sets,
    Writes(Writes),
    /// What a transaction wrote is seen by others from now on.
    Commits,
    /// It changes tables, views or triggers themselves.
    Reshapes,
    /// From now on the connection has something of its own that no other has: a transaction, a lock, a variable, a table for the time being.
    Own,
    Nothing,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reads {
    /// In small letters; none for a question about the server alone (`SELECT @@SESSION.sql_mode`).
    pub tables: Vec<String>,
    /// `SQL_CALC_FOUND_ROWS`: the app asks for the count next.
    pub counts: bool,
    /// The only rows it can give, when that is easy to see.
    pub rows: Option<Rows>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Writes {
    pub tables: Tables,
    pub rows: Option<Rows>,
}

/// Rows of one table that have one of `values` in `column`, all in small letters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rows {
    pub column: String,
    pub values: Vec<String>,
}

impl Rows {
    /// Whether no row can be in both. Only values of plain letters are compared, for a database takes `Ä`, `a` and `A ` for the same.
    #[must_use]
    pub fn is_apart_from(&self, other: &Rows) -> bool {
        self.column == other.column && !self.values.iter().any(|value| other.values.contains(value))
    }
}

/// The functions that give the same for the same values, and the words that a `(` follows without a call.
static KNOWN: [&str; 178] = [
    // Not calls.
    "SELECT", "FROM", "JOIN", "ON", "USING", "WHERE", "AND", "OR", "NOT", "XOR", "IN", "EXISTS", "ANY", "ALL", "SOME", "AS", "BY", "HAVING", "UNION", "EXCEPT", "INTERSECT", "WHEN", "THEN", "ELSE", "CASE", "BETWEEN", "LIKE", "REGEXP",
    "RLIKE", "IS", "INTERVAL", "DISTINCT", "OVER", "PARTITION", "INDEX", "KEY", "VALUES", "MATCH", "AGAINST", "LIMIT", "OFFSET", "DIV", "MOD", "BINARY", "WITH", "RECURSIVE", "LATERAL",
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
    "DATE", "TIME", "TIMESTAMP", "YEAR", "MONTH", "MONTHNAME", "DAY", "DAYNAME", "DAYOFMONTH", "DAYOFWEEK", "DAYOFYEAR", "WEEK", "WEEKDAY", "HOUR", "MINUTE", "SECOND", "QUARTER", "DATE_FORMAT", "DATE_ADD", "DATE_SUB",
];
static KNOWN_TOO: [&str; 24] = [
    "ADDDATE", "SUBDATE", "DATEDIFF", "TIMEDIFF", "TIMESTAMPDIFF", "TIMESTAMPADD", "STR_TO_DATE", "FROM_UNIXTIME", "FROM_DAYS", "TO_DAYS", "TO_SECONDS", "EXTRACT", "LAST_DAY", "MAKEDATE", "YEARWEEK", "WEEKOFYEAR", "JSON_EXTRACT", "JSON_UNQUOTE",
    "JSON_VALUE", "JSON_CONTAINS", "JSON_LENGTH", "JSON_KEYS", "JSON_VALID", "JSON_SEARCH",
];
/// Words that need no `(` to give something else each time, or that do more than read.
static NEVER: [&str; 21] = [
    "CURRENT_TIMESTAMP", "CURRENT_DATE", "CURRENT_TIME", "LOCALTIME", "LOCALTIMESTAMP", "CURRENT_USER", "UTC_DATE", "UTC_TIME", "UTC_TIMESTAMP", "INTO", "LOCK", "SHARE", "SKIP", "PROCEDURE", "SQL_NO_CACHE", "FOR", "INFORMATION_SCHEMA", "PERFORMANCE_SCHEMA",
    "MYSQL", "SYS", "DUAL",
];
/// The settings that a connection may have and still keep answers: they are part of the key.
static CHARSETS: [&str; 6] = ["UTF8", "UTF8MB3", "UTF8MB4", "LATIN1", "ASCII", "BINARY"];

/// The names of tables that hold persons, what they may do, what they bought, or how they are signed in. A name with one of them behind a `_`
/// (`wp_users`) is one too.
static PERSONS: [&str; 36] = [
    "users", "user", "usermeta", "user_meta", "accounts", "account", "members", "member", "customers", "customer", "sessions", "session", "woocommerce_sessions", "tokens", "access_tokens", "personal_access_tokens", "oauth_tokens", "password_resets",
    "password_reset_tokens", "api_keys", "woocommerce_api_keys", "orders", "order", "order_items", "order_itemmeta", "orders_meta", "order_addresses", "order_operational_data", "payment_tokens", "payment_tokenmeta", "carts", "cart", "payments", "invoices", "signups",
    "login_attempts",
];

/// Whether a table holds persons or how they are signed in.
#[must_use]
pub fn is_of_persons(table: &str) -> bool {
    PERSONS.iter().any(|name| table == *name || table.strip_suffix(name).is_some_and(|before| before.ends_with('_')))
}

type Placed = [(Token, Range<usize>)];

fn is_known(word: &str) -> bool {
    KNOWN.contains(&word) || KNOWN_TOO.contains(&word)
}

/// What `text` does. `secret` are the names of columns that no answer is kept of.
#[must_use]
pub fn does(text: &str, secret: &[String]) -> Does {
    let tokens = placed(text, USUAL);
    let plain: Vec<Token> = tokens.iter().map(|(token, _)| token.clone()).collect();
    let runs_comments = text.contains("/*!") || text.contains("/*M!") || text.contains("/*T!");
    match verb(&plain) {
        "SELECT" => select(text, &tokens, &plain, secret, runs_comments),
        "INSERT" | "REPLACE" | "UPDATE" | "DELETE" if !runs_comments => Does::Writes(Writes { rows: rows_written(text, &tokens), tables: tables_of(text) }),
        "SET" if !runs_comments && is_plain_set(text, &tokens) => Does::Sets,
        "COMMIT" => Does::Commits,
        "ROLLBACK" | "SAVEPOINT" | "RELEASE" => Does::Nothing,
        "SHOW" | "DESCRIBE" | "DESC" | "EXPLAIN" | "USE" | "CHECK" | "ANALYZE" | "OPTIMIZE" | "KILL" | "CHECKSUM" | "HELP" => Does::Nothing,
        // A table for the time being is one of this connection alone; every other change of a table is one for all.
        "CREATE" | "DROP" if plain.iter().take(5).any(|token| token.is(&["TEMPORARY"])) => Does::Own,
        "CREATE" | "ALTER" | "DROP" | "RENAME" | "TRUNCATE" => Does::Reshapes,
        "START" | "BEGIN" | "LOCK" | "SET" | "DO" | "HANDLER" | "XA" | "PREPARE" | "EXECUTE" | "DEALLOCATE" => Does::Own,
        "UNLOCK" => Does::Commits,
        // A procedure, `LOAD DATA`, something new.
        _ => Does::Writes(Writes { tables: Tables::Unknown, rows: None }),
    }
}

fn select(text: &str, tokens: &Placed, plain: &[Token], secret: &[String], runs_comments: bool) -> Does {
    if plain.len() == 4 && plain[1].is(&["FOUND_ROWS"]) && plain[2] == Token::Open && plain[3] == Token::Close {
        return Does::FoundRows;
    }
    // A lock, and a variable that is set, stay in the connection.
    let has = |words: &[&str]| plain.iter().any(|token| token.is(words));
    let sign = |range: &Range<usize>, sign: &str| text.get(range.clone()) == Some(sign);
    let uses_variable = tokens.windows(2).any(|pair| pair[0].0 == Token::Other && sign(&pair[0].1, "@") && !(pair[1].0 == Token::Other && sign(&pair[1].1, "@")) && !text[..pair[0].1.start].ends_with('@'));
    if uses_variable || has(&["GET_LOCK", "INTO"]) || (has(&["FOR"]) && has(&["UPDATE"])) || (has(&["LOCK"]) && has(&["SHARE"])) {
        return Does::Own;
    }
    if let Some(reads) = of_the_server(plain, tokens, text) {
        return reads;
    }
    let tables = tables_of(text);
    let calls_unknown = plain.windows(2).any(|pair| {
        pair[1] == Token::Open
            && match &pair[0] {
                Token::Word { quoted: true, .. } => !is_table_place(plain, text, tokens, &pair[0]),
                Token::Word { text, quoted: false } => !is_known(text) && !is_unix_time_of_a_value(plain, text),
                _ => false,
            }
    });
    let reads_secret = plain.iter().any(|token| matches!(token, Token::Word { text, .. } if secret.iter().any(|name| name.eq_ignore_ascii_case(text))));
    let Tables::Known(names) = &tables else { return Does::Looks(tables) };
    if runs_comments || text.len() > MOST_TEXT || calls_unknown || reads_secret || has(&NEVER) || names.iter().any(|name| is_of_persons(name)) {
        return Does::Looks(tables);
    }
    let one = names.len() == 1 && plain.iter().filter(|token| token.is(&["SELECT"])).count() == 1 && !has(&["JOIN", "STRAIGHT_JOIN", "UNION"]);
    let rows = if one { rows_of_where(text, tokens) } else { None };
    Does::Reads(Reads { tables: names.clone(), counts: has(&["SQL_CALC_FOUND_ROWS"]), rows })
}

/// A quoted name with a `(` behind it is a call, but for the columns of a table that a list follows (`USING (...)` has no name there): so
/// there is no place where it is none.
fn is_table_place(_: &[Token], _: &str, _: &Placed, _: &Token) -> bool {
    false
}

/// `UNIX_TIMESTAMP(post_date)` is a value like any other; without one in it, it is the clock.
fn is_unix_time_of_a_value(plain: &[Token], word: &str) -> bool {
    word == "UNIX_TIMESTAMP" && plain.windows(3).filter(|three| three[0].is(&["UNIX_TIMESTAMP"])).all(|three| three[1] == Token::Open && three[2] != Token::Close)
}

/// `SELECT @@SESSION.sql_mode`, `SELECT VERSION()`: about the server and the settings of the connection, which are part of the key.
fn of_the_server(plain: &[Token], tokens: &Placed, text: &str) -> Option<Does> {
    if plain.iter().any(|token| token.is(&["FROM"])) {
        return None;
    }
    static SETTINGS: [&str; 16] = [
        "SQL_MODE", "VERSION", "VERSION_COMMENT", "CHARACTER_SET_CLIENT", "CHARACTER_SET_CONNECTION", "CHARACTER_SET_RESULTS", "CHARACTER_SET_DATABASE", "CHARACTER_SET_SERVER", "COLLATION_CONNECTION", "COLLATION_DATABASE", "COLLATION_SERVER", "MAX_ALLOWED_PACKET",
        "LOWER_CASE_TABLE_NAMES", "TIME_ZONE", "SYSTEM_TIME_ZONE", "WAIT_TIMEOUT",
    ];
    let words_fit = plain[1..].iter().all(|token| match token {
        Token::Word { text, quoted: false } => SETTINGS.contains(&text.as_str()) || ["SESSION", "GLOBAL", "AS", "DATABASE", "SCHEMA"].contains(&text.as_str()),
        Token::Comma | Token::Dot | Token::Open | Token::Close => true,
        Token::Other => true,
        _ => false,
    });
    let signs_fit = tokens.iter().filter(|(token, _)| *token == Token::Other).all(|(_, range)| text.get(range.clone()) == Some("@"));
    // Any `(` stands behind VERSION, DATABASE or SCHEMA and has nothing in it.
    let calls_fit = plain.windows(2).all(|pair| pair[1] != Token::Open || pair[0].is(&["VERSION", "DATABASE", "SCHEMA"])) && plain.windows(2).all(|pair| pair[0] != Token::Open || pair[1] == Token::Close);
    (plain.len() > 1 && words_fit && signs_fit && calls_fit).then(|| Does::Reads(Reads::default()))
}

/// Whether a `SET` changes only settings that can be said again on another connection, and none that changes how a text is read.
fn is_plain_set(text: &str, tokens: &Placed) -> bool {
    let words: Vec<&str> = tokens.iter().filter_map(|(token, _)| token.word()).collect();
    let other = |word: &&str| ["GLOBAL", "PERSIST", "PASSWORD", "ROLE", "TRANSACTION", "SELECT", "STATEMENT", "RESOURCE", "CONFIG", "TIDB_MULTI_STATEMENT_MODE"].contains(word);
    let own_variable = tokens.windows(2).any(|pair| pair[0].0 == Token::Other && &text[pair[0].1.clone()] == "@" && matches!(pair[1].0, Token::Word { .. } | Token::Value) && !text[..pair[0].1.start].ends_with('@'));
    let upper = text.to_ascii_uppercase();
    let reads_apart = upper.contains("ANSI") || upper.contains("NO_BACKSLASH_ESCAPES") || upper.contains("ORACLE") || upper.contains("MSSQL") || upper.contains("DB2") || upper.contains("POSTGRESQL") || upper.contains("MAXDB");
    let calls = tokens.iter().any(|(token, _)| *token == Token::Open);
    // `autocommit = 0` begins a transaction that never says so.
    let commits = words.contains(&"AUTOCOMMIT") && !tokens.iter().any(|(token, range)| *token == Token::Value && &text[range.clone()] == "1") && !words.contains(&"ON");
    let charset = words.iter().any(|word| ["NAMES", "CHARACTER", "CHARSET", "CHARACTER_SET_CLIENT", "CHARACTER_SET_CONNECTION", "CHARACTER_SET_RESULTS"].contains(word));
    let charset_fits = !charset || CHARSETS.iter().any(|name| upper.split(|c: char| !c.is_ascii_alphanumeric()).any(|part| part == *name));
    !words.iter().any(other) && !own_variable && !reads_apart && !calls && !commits && charset_fits
}

/// A value that can be compared without the rules of a collation: plain letters, digits and a few signs, in small letters.
fn simple(text: &str, token: &Token, range: &Range<usize>) -> Option<String> {
    let part = text.get(range.clone())?;
    let inside = match (token, part.chars().next()?) {
        (Token::Value, '\'' | '"') if part.len() >= 3 => &part[1..part.len() - 1],
        // A number is compared as a text only when it has one way to be written.
        (Token::Value, '1'..='9') if part.bytes().all(|byte| byte.is_ascii_digit()) => part,
        _ => return None,
    };
    (inside.len() <= 191 && inside.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_-.:/".contains(&byte)) && !inside.starts_with('0')).then(|| inside.to_ascii_lowercase())
}

/// The clauses that end a `WHERE` at its own level.
static ENDS: [&str; 9] = ["GROUP", "HAVING", "ORDER", "LIMIT", "UNION", "WINDOW", "RETURNING", "EXCEPT", "INTERSECT"];

/// The one condition `column = value` or `column IN (values)` that every row of the statement has to meet.
fn rows_of_where(text: &str, tokens: &Placed) -> Option<Rows> {
    let start = tokens.iter().position(|(token, _)| token.is(&["WHERE"]))? + 1;
    let mut depth = 0i32;
    let mut parts: Vec<Vec<&(Token, Range<usize>)>> = vec![Vec::new()];
    for one in &tokens[start..] {
        match &one.0 {
            Token::Open => depth += 1,
            Token::Close => depth -= 1,
            token if depth == 0 && token.is(&ENDS) => break,
            // `a = 1 OR b`, `a = 1 XOR b`, `a BETWEEN 1 AND 2`: nothing is sure for every row.
            token if depth == 0 && token.is(&["OR", "XOR", "BETWEEN"]) => return None,
            token if depth == 0 && token.is(&["AND"]) => {
                parts.push(Vec::new());
                continue;
            }
            Token::Other if depth == 0 && matches!(text.get(one.1.clone()), Some("|" | "&")) => return None,
            _ => {}
        }
        parts.last_mut()?.push(one);
    }
    parts.iter().find_map(|part| condition(text, part))
}

fn condition(text: &str, part: &[&(Token, Range<usize>)]) -> Option<Rows> {
    // `t.column` names the column of the one table there is.
    let part = if part.get(1).is_some_and(|(token, _)| *token == Token::Dot) { &part[2..] } else { part };
    let Token::Word { text: column, .. } = &part.first()?.0 else { return None };
    let sign = |at: usize, sign: &str| part.get(at).is_some_and(|(token, range)| *token == Token::Other && text.get(range.clone()) == Some(sign));
    let value = |at: usize| part.get(at).and_then(|(token, range)| simple(text, token, range));
    let values = if sign(1, "=") && part.len() == 3 {
        vec![value(2)?]
    } else if part.get(1)?.0.is(&["IN"]) && part.get(2)?.0 == Token::Open && part.last()?.0 == Token::Close {
        let inside = &part[3..part.len() - 1];
        let commas = inside.iter().skip(1).step_by(2).all(|(token, _)| *token == Token::Comma);
        if !commas || inside.len() % 2 == 0 {
            return None;
        }
        (0..inside.len()).step_by(2).map(|at| value(at + 3)).collect::<Option<Vec<_>>>()?
    } else {
        return None;
    };
    Some(Rows { column: column.to_ascii_lowercase(), values })
}

/// The only rows that a write can touch, before and after it.
fn rows_written(text: &str, tokens: &Placed) -> Option<Rows> {
    let is = |words: &[&str]| tokens.iter().any(|(token, _)| token.is(words));
    let one_table = matches!(tables_of(text), Tables::Known(names) if names.len() == 1);
    if !one_table || is(&["JOIN", "SELECT", "DUPLICATE", "REPLACE"]) {
        return None;
    }
    let first = tokens.first()?.0.word()?;
    match first {
        "DELETE" => rows_of_where(text, tokens),
        "UPDATE" => {
            let rows = rows_of_where(text, tokens)?;
            let set = tokens.iter().position(|(token, _)| token.is(&["SET"]))?;
            let end = tokens.iter().position(|(token, _)| token.is(&["WHERE"]))?;
            // A row that gets another value in the column leaves the rows that are named.
            let names_it = tokens.get(set..end)?.iter().any(|(token, _)| matches!(token, Token::Word { text, .. } if text.eq_ignore_ascii_case(&rows.column)));
            (!names_it).then_some(rows)
        }
        "INSERT" => inserted(text, tokens),
        _ => None,
    }
}

/// `INSERT INTO t (a, b) VALUES ('x', 'y')`: the rows with the first value that is simple. Any row a `SELECT` names by another column is one
/// that this cannot tell, so the first column that holds a plain name is taken.
fn inserted(text: &str, tokens: &Placed) -> Option<Rows> {
    let open = tokens.iter().position(|(token, _)| *token == Token::Open)?;
    let close = open + tokens[open..].iter().position(|(token, _)| *token == Token::Close)?;
    let columns: Vec<&str> = tokens[open + 1..close].iter().filter_map(|(token, _)| if let Token::Word { text, .. } = token { Some(text.as_str()) } else { None }).collect();
    if !tokens.get(close + 1)?.0.is(&["VALUES", "VALUE"]) || tokens.get(close + 2)?.0 != Token::Open {
        return None;
    }
    let mut depth = 0i32;
    let (mut row, mut cells) = (0usize, vec![Vec::new()]);
    for one in &tokens[close + 2..] {
        match one.0 {
            Token::Open => {
                depth += 1;
                if depth == 1 {
                    row += 1;
                    continue;
                }
            }
            Token::Close => {
                depth -= 1;
                if depth == 0 {
                    continue;
                }
            }
            Token::Comma if depth == 1 => {
                cells.push(Vec::new());
                continue;
            }
            _ => {}
        }
        if depth >= 1 {
            cells.last_mut()?.push(one);
        }
    }
    if row != 1 || cells.len() != columns.len() {
        return None;
    }
    columns.iter().zip(&cells).find_map(|(column, cell)| match cell.as_slice() {
        [(token, range)] if matches!(text.get(range.clone()), Some(part) if part.starts_with(['\'', '"'])) => Some(Rows { column: column.to_ascii_lowercase(), values: vec![simple(text, token, range)?] }),
        _ => None,
    })
}

#[cfg(test)]
#[path = "judge_test.rs"]
mod tests;
