//! The normalizer of the SQL gate: one statement in the MySQL dialect becomes a template and the values that were in it.
//!
//! It is a tokenizer, not a parser. It decides nothing about what a statement does. It only says where a value is, so that the gate can
//! look the template up in the approved set and bind the values to the stored text of that template. The text a client sent never
//! runs: if the tokenizer reads a text differently from the database, the outcome is a template that is not approved (a denial) or a
//! wrong value in an approved statement, never another statement.
//!
//! The canonical form:
//! - a string (`'...'`, `"..."` unless the dialect has `ansi_quotes`) and a number is `?`;
//! - a hexadecimal literal (`X'..'`, `0x..`) stays in the text: it is a number in one place and bytes in another, which only the database
//!   knows. For SQLite `0x..` is a number;
//! - a `?` of the client (a real prepared statement) stays `?` and has no value;
//! - `IN (` followed only by values is `IN (?+)`, one slot that holds the list;
//! - a number that is a position (`ORDER BY 2`, `GROUP BY 1, 2`) or a size of a type (`CAST(x AS CHAR(10))`) stays in the text;
//! - a comment is a space (which text is one depends on the dialect: [`Dialect::sqlite`]); a run of spaces is one space; a space is kept only where the text had one (so `COUNT(x)` and `COUNT (x)` stay
//!   apart, as MySQL reads them apart);
//! - one `;` at the end is dropped; a second statement is refused;
//! - `/*! ... */`, `/*M! ... */` and `/*+ ... */` (they run as SQL in MySQL or MariaDB) are refused, and so are `@` variables, charset introducers and bit literals.
//!
//! Every input is capped ([`Limits`]); a text over a cap is refused with a reason, never cut and never a panic.

use std::fmt;

/// What the dialect of an alias says about strings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dialect {
    /// A backslash escapes the next character in a string (MySQL's default; off with the mode `NO_BACKSLASH_ESCAPES`).
    pub backslash_escapes: bool,
    /// `"..."` is a name, not a string (the mode `ANSI_QUOTES`).
    pub ansi_quotes: bool,
    /// The text is for SQLite: `--` starts a comment without a space after it and `#` never does, `[...]` is a name, `0x1F` a number.
    pub sqlite: bool,
}

impl Dialect {
    /// SQLite and libSQL: a backslash is an ordinary character and `"x"` is a name.
    pub const SQLITE: Dialect = Dialect { backslash_escapes: false, ansi_quotes: true, sqlite: true };
}

impl Default for Dialect {
    fn default() -> Dialect {
        Dialect { backslash_escapes: true, ansi_quotes: false, sqlite: false }
    }
}

/// The caps of one normalization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The longest text, in bytes.
    pub max_text: usize,
    /// The most tokens of one text.
    pub max_tokens: usize,
    /// The most values in one `IN (?+)` list.
    pub max_list: usize,
}

/// The defaults of [`Limits`] (DESIGN 4.8).
pub const DEFAULT_LIMITS: Limits = Limits { max_text: 16 * 1024, max_tokens: 4096, max_list: 256 };
/// The hard caps: a setting above one of them is lowered to it.
pub const HARD_LIMITS: Limits = Limits { max_text: 64 * 1024, max_tokens: 16_384, max_list: 4096 };

impl Default for Limits {
    fn default() -> Limits {
        DEFAULT_LIMITS
    }
}

impl Limits {
    /// The same limits, each at most its hard cap and at least 1.
    #[must_use]
    pub fn capped(self) -> Limits {
        Limits {
            max_text: self.max_text.clamp(1, HARD_LIMITS.max_text),
            max_tokens: self.max_tokens.clamp(1, HARD_LIMITS.max_tokens),
            max_list: self.max_list.clamp(1, HARD_LIMITS.max_list),
        }
    }
}

/// One value taken out of a text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Value {
    /// An integer that fits 64 bits.
    Int(i64),
    /// Any other number, as it was written (a decimal, an exponent, an integer above 64 bits).
    Number(String),
    /// A string, unescaped.
    Bytes(Vec<u8>),
}

/// One slot of a template, in the order of its `?`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    /// A value that was in the text.
    One(Value),
    /// The values of one `IN (?+)`.
    List(Vec<Value>),
    /// A `?` of the client: its value comes with the execution of a prepared statement.
    Param,
}

/// A text, normalized.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Normalized {
    /// The canonical template.
    pub template: String,
    /// One entry for each `?` and `(?+)` of the template, in order.
    pub slots: Vec<Slot>,
}

/// Why a text is not normalized. Each is a denial of the gate with its code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Empty,
    TooLong { len: usize, max: usize },
    TooManyTokens { max: usize },
    ListTooLong { len: usize, max: usize },
    Unterminated(&'static str),
    MultiStatement,
    ExecutableComment,
    Variable,
    Unsupported(&'static str),
}

impl Refusal {
    /// The reason code of the audit log.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::TooLong { .. } | Refusal::TooManyTokens { .. } | Refusal::ListTooLong { .. } => "AZ_LIMIT_TEXT",
            Refusal::MultiStatement => "AZ_DENIED_MULTI",
            Refusal::ExecutableComment => "AZ_DENIED_COMMENT",
            _ => "AZ_DENIED_TOKENIZE",
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Empty => write!(f, "the statement is empty"),
            Refusal::TooLong { len, max } => write!(f, "the statement is {len} bytes and the most is {max}"),
            Refusal::TooManyTokens { max } => write!(f, "the statement has more than {max} tokens"),
            Refusal::ListTooLong { len, max } => write!(f, "an IN list has {len} values and the most is {max}"),
            Refusal::Unterminated(what) => write!(f, "a {what} is not closed"),
            Refusal::MultiStatement => write!(f, "the text holds more than one statement"),
            Refusal::ExecutableComment => write!(f, "a comment /*! or /*+ runs as SQL and is refused"),
            Refusal::Variable => write!(f, "@ variables are refused: a statement may not keep state on the connection"),
            Refusal::Unsupported(what) => write!(f, "{what} is not read by the gate"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    /// A word: a keyword, a name, an operator word. Kept as written.
    Word(String),
    /// A name in backticks (or in double quotes with `ansi_quotes`), kept as written with its quotes.
    Quoted(String),
    /// One character of punctuation or of an operator.
    Punct(char),
    /// A value that becomes `?`.
    Value(Value),
    /// A literal that stays in the text.
    Fixed(String),
    /// A `?` of the client.
    Param,
    /// An `IN` list of values, rendered `(?+)`.
    List(Vec<Value>),
}

#[derive(Clone, Debug)]
struct Tok {
    kind: Kind,
    space_before: bool,
}

/// Normalizes `text` (DESIGN 4.4).
///
/// # Errors
///
/// A [`Refusal`] for a text that is not read: over a cap, not closed, more than one statement, an executable comment, a variable, or a
/// literal form that the gate does not take.
pub fn normalize(text: &str, dialect: Dialect, limits: Limits) -> Result<Normalized, Refusal> {
    let limits = limits.capped();
    if text.len() > limits.max_text {
        return Err(Refusal::TooLong { len: text.len(), max: limits.max_text });
    }
    let tokens = tokenize(text.as_bytes(), dialect, limits)?;
    if tokens.is_empty() {
        return Err(Refusal::Empty);
    }
    let tokens = fold_lists(tokens, limits)?;
    Ok(render(tokens))
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
}

fn upper_is(tok: Option<&Tok>, word: &str) -> bool {
    matches!(tok, Some(Tok { kind: Kind::Word(text), .. }) if text.eq_ignore_ascii_case(word))
}

/// The words after which a number in an `ORDER BY` or `GROUP BY` list is no longer a position.
const CLAUSE_END: [&str; 10] = ["LIMIT", "HAVING", "UNION", "WINDOW", "FOR", "INTO", "LOCK", "OFFSET", "WHERE", "FROM"];

struct Lexer<'a> {
    bytes: &'a [u8],
    at: usize,
    dialect: Dialect,
    out: Vec<Tok>,
    space: bool,
    max_tokens: usize,
    /// Inside an `ORDER BY` / `GROUP BY` list, at this paren depth.
    by_clause: Option<usize>,
    /// Inside the parens of a type after `AS` (`CHAR(10)`), at this paren depth.
    type_paren: Option<usize>,
    depth: usize,
}

impl Lexer<'_> {
    fn push(&mut self, kind: Kind) -> Result<(), Refusal> {
        if self.out.len() >= self.max_tokens {
            return Err(Refusal::TooManyTokens { max: self.max_tokens });
        }
        self.out.push(Tok { kind, space_before: self.space });
        self.space = false;
        Ok(())
    }

    fn peek(&self, ahead: usize) -> Option<u8> {
        self.bytes.get(self.at + ahead).copied()
    }

    /// A string that starts at the quote `quote` (the lexer stands on it); returns its bytes, unescaped.
    fn string(&mut self, quote: u8) -> Result<Vec<u8>, Refusal> {
        self.at += 1;
        let mut value = Vec::new();
        loop {
            let Some(byte) = self.peek(0) else { return Err(Refusal::Unterminated("string")) };
            if byte == quote {
                if self.peek(1) == Some(quote) {
                    value.push(quote);
                    self.at += 2;
                    continue;
                }
                self.at += 1;
                return Ok(value);
            }
            if byte == b'\\' && self.dialect.backslash_escapes {
                let Some(next) = self.peek(1) else { return Err(Refusal::Unterminated("string")) };
                match next {
                    b'0' => value.push(0),
                    b'b' => value.push(8),
                    b'n' => value.push(b'\n'),
                    b'r' => value.push(b'\r'),
                    b't' => value.push(b'\t'),
                    b'Z' => value.push(0x1a),
                    // MySQL keeps the backslash of \% and \_ (they matter to LIKE).
                    b'%' | b'_' => value.extend_from_slice(&[b'\\', next]),
                    other => value.push(other),
                }
                self.at += 2;
                continue;
            }
            value.push(byte);
            self.at += 1;
        }
    }

    /// A name that ends at `quote`, kept with its quotes. The quote twice is the quote itself, but not in `[...]`.
    fn quoted_name(&mut self, quote: u8) -> Result<String, Refusal> {
        let start = self.at;
        self.at += 1;
        loop {
            match self.peek(0) {
                None => return Err(Refusal::Unterminated("quoted name")),
                Some(byte) if byte == quote => {
                    if quote != b']' && self.peek(1) == Some(quote) {
                        self.at += 2;
                        continue;
                    }
                    self.at += 1;
                    return Ok(String::from_utf8_lossy(&self.bytes[start..self.at]).into_owned());
                }
                Some(_) => self.at += 1,
            }
        }
    }

    /// Whether a number here stays in the text: a position in `ORDER BY` / `GROUP BY`, or the size in the parens of a type.
    fn number_is_fixed(&self) -> bool {
        if self.type_paren.is_some() {
            return true;
        }
        if self.by_clause.is_some() {
            let last = self.out.last();
            return upper_is(last, "BY") || matches!(last, Some(Tok { kind: Kind::Punct(','), .. }));
        }
        false
    }

    fn number(&mut self) -> Result<(), Refusal> {
        let start = self.at;
        if self.peek(0) == Some(b'0') && matches!(self.peek(1), Some(b'x' | b'X')) {
            self.at += 2;
            let digits = self.at;
            while self.peek(0).is_some_and(|b| b.is_ascii_hexdigit()) {
                self.at += 1;
            }
            if self.peek(0).is_some_and(is_word_byte) {
                return Err(Refusal::Unsupported("a word that starts with 0x"));
            }
            if self.dialect.sqlite {
                let number = std::str::from_utf8(&self.bytes[digits..self.at]).ok().and_then(|digits| u64::from_str_radix(digits, 16).ok());
                // 64 bits, of which the first is the sign.
                let number = number.ok_or(Refusal::Unsupported("a hexadecimal number of more than 64 bits"))?;
                return self.push(Kind::Value(Value::Int(i64::from_le_bytes(number.to_le_bytes()))));
            }
            if self.at == digits {
                return Err(Refusal::Unsupported("a hexadecimal number without digits"));
            }
            let raw = String::from_utf8_lossy(&self.bytes[start..self.at]).into_owned();
            return self.push(Kind::Fixed(raw));
        }
        if self.peek(0) == Some(b'0') && matches!(self.peek(1), Some(b'b' | b'B')) && self.peek(2).is_some_and(|b| b == b'0' || b == b'1') {
            return Err(Refusal::Unsupported("a bit literal"));
        }
        let mut decimal = false;
        while let Some(byte) = self.peek(0) {
            match byte {
                b'0'..=b'9' => self.at += 1,
                b'.' if !decimal => {
                    decimal = true;
                    self.at += 1;
                }
                b'e' | b'E' if self.peek(1).is_some_and(|b| b.is_ascii_digit() || b == b'+' || b == b'-') => {
                    decimal = true;
                    self.at += 2;
                }
                _ => break,
            }
        }
        if decimal && self.peek(0).is_some_and(is_word_byte) {
            // `1.5FOR UPDATE` is a number and a keyword for MySQL, and one word for a reader that does not know it.
            return Err(Refusal::Unsupported("a word right behind a number"));
        }
        if self.peek(0).is_some_and(is_word_byte) {
            // `1abc` is a name in MySQL (names may start with a digit): kept as a word.
            while self.peek(0).is_some_and(is_word_byte) {
                self.at += 1;
            }
            let word = String::from_utf8_lossy(&self.bytes[start..self.at]).into_owned();
            return self.push(Kind::Word(word));
        }
        let raw = String::from_utf8_lossy(&self.bytes[start..self.at]).into_owned();
        if self.number_is_fixed() {
            return self.push(Kind::Fixed(raw));
        }
        let value = if decimal { Value::Number(raw) } else { raw.parse::<i64>().map_or(Value::Number(raw), Value::Int) };
        self.push(Kind::Value(value))
    }

    fn word(&mut self) -> Result<(), Refusal> {
        let start = self.at;
        while self.peek(0).is_some_and(is_word_byte) {
            self.at += 1;
        }
        let word = String::from_utf8_lossy(&self.bytes[start..self.at]).into_owned();
        // A charset introducer (`_utf8mb4'x'`), a national string (`N'x'`), a hex string (`X'0a'`), a bit string (`B'01'`).
        if self.peek(0) == Some(b'\'') {
            if word.starts_with('_') {
                return Err(Refusal::Unsupported("a charset introducer"));
            }
            match word.as_str() {
                "x" | "X" => {
                    let body = self.string(b'\'')?;
                    if body.len() % 2 != 0 || !body.iter().all(u8::is_ascii_hexdigit) {
                        return Err(Refusal::Unsupported("a hex string with an odd count or a letter that is no hex digit"));
                    }
                    return self.push(Kind::Fixed(format!("X'{}'", String::from_utf8_lossy(&body))));
                }
                "n" | "N" => {
                    let value = self.string(b'\'')?;
                    return self.push(Kind::Value(Value::Bytes(value)));
                }
                "b" | "B" => return Err(Refusal::Unsupported("a bit literal")),
                _ => {}
            }
        }
        if word.eq_ignore_ascii_case("BY") && (upper_is(self.out.last(), "ORDER") || upper_is(self.out.last(), "GROUP")) {
            self.by_clause = Some(self.depth);
        } else if CLAUSE_END.iter().any(|end| word.eq_ignore_ascii_case(end)) {
            self.by_clause = None;
        }
        self.push(Kind::Word(word))
    }

    fn skip_block_comment(&mut self) -> Result<(), Refusal> {
        // MariaDB runs `/*M! ... */` too.
        if matches!(self.peek(2), Some(b'!' | b'+')) || (matches!(self.peek(2), Some(b'M' | b'm')) && self.peek(3) == Some(b'!')) {
            return Err(Refusal::ExecutableComment);
        }
        self.at += 2;
        loop {
            match (self.peek(0), self.peek(1)) {
                (None, _) => return Err(Refusal::Unterminated("comment")),
                (Some(b'*'), Some(b'/')) => {
                    self.at += 2;
                    self.space = true;
                    return Ok(());
                }
                _ => self.at += 1,
            }
        }
    }

    /// Whether a comment to the end of the line starts here. What one database reads as a comment is part of the statement for the other.
    fn at_line_comment(&self) -> bool {
        match self.peek(0) {
            Some(b'#') => !self.dialect.sqlite,
            Some(b'-') => self.peek(1) == Some(b'-') && (self.dialect.sqlite || self.peek(2).is_none_or(|byte| byte <= b' ' || byte == 0x7f)),
            _ => false,
        }
    }

    fn skip_line_comment(&mut self) {
        while let Some(byte) = self.peek(0) {
            self.at += 1;
            if byte == b'\n' {
                break;
            }
        }
        self.space = true;
    }

    /// After a `;`: only spaces and comments may follow.
    fn only_trailer_left(&mut self) -> Result<(), Refusal> {
        loop {
            match self.peek(0) {
                None => return Ok(()),
                Some(b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c) => self.at += 1,
                Some(_) if self.at_line_comment() => self.skip_line_comment(),
                Some(b'/') if self.peek(1) == Some(b'*') => self.skip_block_comment()?,
                Some(_) => return Err(Refusal::MultiStatement),
            }
        }
    }

    fn run(&mut self) -> Result<(), Refusal> {
        while let Some(byte) = self.peek(0) {
            match byte {
                b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c => {
                    self.at += 1;
                    self.space = true;
                }
                _ if self.at_line_comment() => self.skip_line_comment(),
                b'[' if self.dialect.sqlite => {
                    let name = self.quoted_name(b']')?;
                    self.push(Kind::Quoted(name))?;
                }
                // No statement of the database has one outside a string; another reader could take it for the start of a name.
                b'[' | b']' | b'#' => return Err(Refusal::Unsupported("a square bracket or a #")),
                b'/' if self.peek(1) == Some(b'*') => self.skip_block_comment()?,
                b'\'' => {
                    let value = self.string(b'\'')?;
                    self.push(Kind::Value(Value::Bytes(value)))?;
                }
                b'"' if !self.dialect.ansi_quotes => {
                    let value = self.string(b'"')?;
                    self.push(Kind::Value(Value::Bytes(value)))?;
                }
                b'"' => {
                    let name = self.quoted_name(b'"')?;
                    self.push(Kind::Quoted(name))?;
                }
                b'`' => {
                    let name = self.quoted_name(b'`')?;
                    self.push(Kind::Quoted(name))?;
                }
                b'0'..=b'9' => self.number()?,
                // `.5` is a number; `t.5` (a name after a dot) is not.
                b'.' if self.peek(1).is_some_and(|b| b.is_ascii_digit()) && (self.space || !matches!(self.out.last(), Some(Tok { kind: Kind::Word(_) | Kind::Quoted(_) | Kind::Punct(')'), .. }))) => self.number()?,
                b'@' => return Err(Refusal::Variable),
                b'?' => {
                    self.at += 1;
                    self.push(Kind::Param)?;
                }
                b';' => {
                    self.at += 1;
                    return self.only_trailer_left();
                }
                b'(' => {
                    let after_as_type = matches!(self.out.last(), Some(Tok { kind: Kind::Word(_), .. })) && self.out.len() >= 2 && upper_is(self.out.get(self.out.len() - 2), "AS");
                    self.depth += 1;
                    if after_as_type && self.type_paren.is_none() {
                        self.type_paren = Some(self.depth);
                    }
                    self.at += 1;
                    self.push(Kind::Punct('('))?;
                }
                b')' => {
                    if self.type_paren == Some(self.depth) {
                        self.type_paren = None;
                    }
                    if self.by_clause.is_some_and(|at| self.depth <= at) {
                        self.by_clause = None;
                    }
                    self.depth = self.depth.saturating_sub(1);
                    self.at += 1;
                    self.push(Kind::Punct(')'))?;
                }
                _ if is_word_byte(byte) => self.word()?,
                _ => {
                    self.at += 1;
                    self.push(Kind::Punct(char::from(byte)))?;
                }
            }
        }
        Ok(())
    }
}

fn tokenize(bytes: &[u8], dialect: Dialect, limits: Limits) -> Result<Vec<Tok>, Refusal> {
    let mut lexer = Lexer { bytes, at: 0, dialect, out: Vec::new(), space: false, max_tokens: limits.max_tokens, by_clause: None, type_paren: None, depth: 0 };
    lexer.run()?;
    Ok(lexer.out)
}

/// `IN ( v , v , ... )` with values only becomes one list token. A list with a `?` of the client, a name or an expression stays as it is.
fn fold_lists(tokens: Vec<Tok>, limits: Limits) -> Result<Vec<Tok>, Refusal> {
    let mut out: Vec<Tok> = Vec::with_capacity(tokens.len());
    let mut at = 0;
    while at < tokens.len() {
        let tok = &tokens[at];
        out.push(tok.clone());
        at += 1;
        if !matches!(&tok.kind, Kind::Word(word) if word.eq_ignore_ascii_case("IN")) {
            continue;
        }
        let Some(open) = tokens.get(at) else { continue };
        if open.kind != Kind::Punct('(') {
            continue;
        }
        let mut values = Vec::new();
        let mut look = at + 1;
        let mut closed = false;
        loop {
            match tokens.get(look).map(|tok| &tok.kind) {
                Some(Kind::Value(value)) => values.push(value.clone()),
                _ => break,
            }
            look += 1;
            match tokens.get(look).map(|tok| &tok.kind) {
                Some(Kind::Punct(',')) => look += 1,
                Some(Kind::Punct(')')) => {
                    closed = true;
                    break;
                }
                _ => break,
            }
        }
        if !closed || values.is_empty() {
            continue;
        }
        if values.len() > limits.max_list {
            return Err(Refusal::ListTooLong { len: values.len(), max: limits.max_list });
        }
        out.push(Tok { kind: Kind::List(values), space_before: open.space_before });
        at = look + 1;
    }
    Ok(out)
}

fn render(tokens: Vec<Tok>) -> Normalized {
    let mut template = String::new();
    let mut slots = Vec::new();
    for tok in tokens {
        if tok.space_before && !template.is_empty() {
            template.push(' ');
        }
        match tok.kind {
            Kind::Word(text) | Kind::Quoted(text) | Kind::Fixed(text) => template.push_str(&text),
            Kind::Punct(c) => template.push(c),
            Kind::Value(value) => {
                template.push('?');
                slots.push(Slot::One(value));
            }
            Kind::Param => {
                template.push('?');
                slots.push(Slot::Param);
            }
            Kind::List(values) => {
                template.push_str("(?+)");
                slots.push(Slot::List(values));
            }
        }
    }
    Normalized { template, slots }
}

#[cfg(test)]
#[path = "normalize_test.rs"]
mod tests;
