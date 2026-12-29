//! The tokens of a statement, as every rule of the gate reads them: what a statement does ([`super::allowlist::Kind::guess`]), what no
//! visitor may run ([`super::classify::hard_rule`]), which tables it names ([`super::resultcache::tables_of`]). One reader for all of
//! them, so that none sees a word where another sees a name.
//!
//! It reads templates of [`super::normalize::normalize`], which have no comment and no string, and also the text an app sent, which has.

use std::ops::Range;

/// How a text is read, where databases and the modes of a session differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    /// A backslash in a string takes the character after it (`NO_BACKSLASH_ESCAPES` of MySQL is off).
    pub backslash: bool,
    /// `"a"` is a string and no name (`ANSI_QUOTES` of MySQL is off).
    pub double_is_text: bool,
    /// `[a]` is a name.
    pub brackets: bool,
    /// `/*T! ... */` and `/*T![feature] ... */` run (TiDB).
    pub tidb_comments: bool,
}

/// The rules of the gate, for a text of any database.
static GATE: Rules = Rules { backslash: true, double_is_text: false, brackets: true, tidb_comments: false };

/// One token: a name or a keyword in upper case (quoted or not), a mark for a value, or a sign.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    Word { text: String, quoted: bool },
    /// A `?`.
    Mark,
    /// A string or a number.
    Value,
    Dot,
    Comma,
    Open,
    Close,
    Other,
}

impl Token {
    /// The text of a keyword or of a name without quotes.
    #[must_use]
    pub fn word(&self) -> Option<&str> {
        match self {
            Token::Word { text, quoted: false } => Some(text),
            _ => None,
        }
    }

    /// Whether this is one of `words`, without quotes.
    #[must_use]
    pub fn is(&self, words: &[&str]) -> bool {
        self.word().is_some_and(|text| words.contains(&text))
    }
}

/// Whether `c` is part of a word: databases count every character outside ASCII as a letter, spaces and signs among them.
fn in_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$' || !c.is_ascii()
}

/// The characters of a text and the place of the next one.
#[derive(Clone)]
struct Chars<'a> {
    text: &'a str,
    at: usize,
}

impl Iterator for Chars<'_> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        let found = self.peek()?;
        self.at += found.len_utf8();
        Some(found)
    }
}

impl Chars<'_> {
    fn peek(&self) -> Option<char> {
        self.text[self.at..].chars().next()
    }

    fn next_if(&mut self, check: impl FnOnce(char) -> bool) -> Option<char> {
        self.peek().filter(|next| check(*next)).and_then(|_| self.next())
    }

    fn skip_digits(&mut self) {
        while self.next_if(|next| next.is_ascii_digit()).is_some() {}
    }

    /// Whether the exponent of a number comes next: `e5`, `E+5`.
    fn exponent(&self) -> bool {
        let mut ahead = self.clone();
        matches!(ahead.next(), Some('e' | 'E')) && ahead.next().is_some_and(|next| next.is_ascii_digit() || next == '+' || next == '-')
    }
}

/// The tokens of `text`.
#[must_use]
pub fn tokens(text: &str) -> Vec<Token> {
    placed(text, GATE).into_iter().map(|(token, _)| token).collect()
}

/// [`placed`] by the rules of the gate, for a text of [`super::normalize::normalize`].
#[must_use]
pub fn placed_by_the_gate(text: &str) -> Vec<(Token, Range<usize>)> {
    placed(text, GATE)
}

/// The tokens of `text` as `rules` read them, each with its place in it: the bytes from its first to its last, quotes included.
#[must_use]
pub fn placed(text: &str, rules: Rules) -> Vec<(Token, Range<usize>)> {
    let mut out: Vec<(Token, Range<usize>)> = Vec::new();
    let mut chars = Chars { text, at: 0 };
    loop {
        let from = chars.at;
        let Some(c) = chars.next() else { return out };
        // At most two signs for one round; everything else is one token or none.
        let mut twice = false;
        let token = match c {
            _ if c.is_ascii_whitespace() || c == '\u{b}' => None,
            '`' | '"' | '[' if (c != '"' || !rules.double_is_text) && (c != '[' || rules.brackets) => {
                let end = if c == '[' { ']' } else { c };
                let mut name = String::new();
                while let Some(inner) = chars.next() {
                    if inner == end {
                        // The quote twice is the quote itself.
                        if c == '[' || chars.next_if(|next| next == end).is_none() {
                            break;
                        }
                    }
                    name.push(inner.to_ascii_uppercase());
                }
                Some(Token::Word { text: name, quoted: true })
            }
            '\'' | '"' => {
                while let Some(inner) = chars.next() {
                    if inner == '\\' && rules.backslash {
                        chars.next();
                    } else if inner == c && chars.next_if(|next| next == c).is_none() {
                        break;
                    }
                }
                Some(Token::Value)
            }
            '#' => {
                while chars.next().is_some_and(|inner| inner != '\n') {}
                None
            }
            '-' if chars.peek() == Some('-') => {
                chars.next();
                if chars.peek().is_none_or(|next| next <= ' ' || next == '\u{7f}') {
                    while chars.next().is_some_and(|inner| inner != '\n') {}
                    None
                } else {
                    twice = true;
                    Some(Token::Other)
                }
            }
            '/' if chars.peek() == Some('*') => {
                chars.next();
                let letter = chars.next_if(|next| matches!(next, 'M' | 'm') || (rules.tidb_comments && next == 'T'));
                if chars.next_if(|next| next == '!').is_some() {
                    // It runs: what is in it counts, and its end is a sign.
                    chars.skip_digits();
                    if letter == Some('T') && chars.next_if(|next| next == '[').is_some() {
                        while chars.next().is_some_and(|inner| inner != ']') {}
                    }
                    continue;
                }
                let mut last = letter.unwrap_or(' ');
                for inner in chars.by_ref() {
                    if last == '*' && inner == '/' {
                        break;
                    }
                    last = inner;
                }
                None
            }
            // A number with a point or an exponent ends where it ends: `1.5FOR` is a number and a keyword. After a dot it is a name.
            _ if c.is_ascii_digit() && out.last().is_none_or(|(token, _)| *token != Token::Dot) => {
                chars.skip_digits();
                let mut number = chars.next_if(|next| next == '.').is_some();
                if number {
                    chars.skip_digits();
                }
                if chars.exponent() {
                    number = true;
                    chars.nth(1);
                    chars.skip_digits();
                }
                if !number && chars.peek().is_some_and(in_word) {
                    while chars.next_if(in_word).is_some() {}
                    Some(Token::Word { text: text[from..chars.at].to_ascii_uppercase(), quoted: false })
                } else {
                    Some(Token::Value)
                }
            }
            _ if in_word(c) => {
                while chars.next_if(in_word).is_some() {}
                Some(Token::Word { text: text[from..chars.at].to_ascii_uppercase(), quoted: false })
            }
            '?' => Some(Token::Mark),
            '.' => Some(Token::Dot),
            ',' => Some(Token::Comma),
            '(' => Some(Token::Open),
            ')' => Some(Token::Close),
            _ => Some(Token::Other),
        };
        if twice {
            out.extend([(Token::Other, from..from + 1), (Token::Other, from + 1..from + 2)]);
        } else if let Some(token) = token {
            out.push((token, from..chars.at));
        }
    }
}

/// The keyword that says what a statement does; empty when there is none. After `WITH a AS (...), b AS (...)` it is the one that follows
/// the last pair of parentheses; `(SELECT ...) UNION (SELECT ...)` is a `SELECT`.
#[must_use]
pub fn verb(tokens: &[Token]) -> &str {
    let at = tokens.iter().take_while(|token| **token == Token::Open).count();
    let first = tokens.get(at).and_then(Token::word).unwrap_or("");
    if first != "WITH" || at > 0 {
        return first;
    }
    let (mut depth, mut closed) = (0usize, false);
    for token in &tokens[1..] {
        match token {
            Token::Open => (depth, closed) = (depth + 1, false),
            Token::Close => {
                depth = depth.saturating_sub(1);
                closed = depth == 0;
            }
            Token::Word { text, quoted } if depth == 0 && closed && (*quoted || text != "AS") => return if *quoted { "" } else { text },
            _ if depth == 0 => closed = false,
            _ => {}
        }
    }
    ""
}

/// For each `?` of a template whether it is a count of rows (`LIMIT ?, ?`, `OFFSET ?`), which the database takes as a number only.
#[must_use]
pub fn counts_of_rows(template: &str) -> Vec<bool> {
    let tokens = tokens(template);
    let (mut out, mut count) = (Vec::new(), false);
    for (at, token) in tokens.iter().enumerate() {
        match token {
            Token::Mark => out.push(count),
            Token::Comma => {}
            _ => count = token.is(&["LIMIT", "OFFSET", "EXAMINED"]) || (token.is(&["FIRST", "NEXT"]) && at > 0 && tokens[at - 1].is(&["FETCH"])),
        }
    }
    out
}

#[cfg(test)]
#[path = "tokens_test.rs"]
mod tests;
