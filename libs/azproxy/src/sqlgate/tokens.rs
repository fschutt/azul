//! The tokens of a statement, as every rule of the gate reads them: what a statement does ([`super::allowlist::Kind::guess`]), what no
//! visitor may run ([`super::classify::hard_rule`]), which tables it names ([`super::resultcache::tables_of`]). One reader for all of
//! them, so that none sees a word where another sees a name.
//!
//! It reads templates of [`super::normalize::normalize`], which have no comment and no string, and also the text an app sent, which has.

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

/// Whether the exponent of a number comes next: `e5`, `E+5`.
fn exponent(chars: &std::iter::Peekable<std::str::Chars<'_>>) -> bool {
    let mut ahead = chars.clone();
    matches!(ahead.next(), Some('e' | 'E')) && ahead.next().is_some_and(|next| next.is_ascii_digit() || next == '+' || next == '-')
}

/// The tokens of `text`.
#[must_use]
pub fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            _ if c.is_ascii_whitespace() || c == '\u{b}' => {}
            '`' | '"' | '[' => {
                let end = if c == '[' { ']' } else { c };
                let mut text = String::new();
                while let Some(inner) = chars.next() {
                    if inner == end {
                        // The quote twice is the quote itself.
                        if c == '[' || chars.next_if_eq(&end).is_none() {
                            break;
                        }
                    }
                    text.push(inner.to_ascii_uppercase());
                }
                out.push(Token::Word { text, quoted: true });
            }
            '\'' => {
                while let Some(inner) = chars.next() {
                    if inner == '\\' {
                        chars.next();
                    } else if inner == '\'' && chars.next_if_eq(&'\'').is_none() {
                        break;
                    }
                }
                out.push(Token::Value);
            }
            '#' => while chars.next().is_some_and(|inner| inner != '\n') {},
            '-' if chars.peek() == Some(&'-') => {
                chars.next();
                if chars.peek().is_none_or(|next| *next <= ' ' || *next == '\u{7f}') {
                    while chars.next().is_some_and(|inner| inner != '\n') {}
                } else {
                    out.extend([Token::Other, Token::Other]);
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let maria = chars.next_if(|next| matches!(next, 'M' | 'm')).is_some();
                if chars.next_if_eq(&'!').is_some() {
                    // It runs: what is in it counts, and its end is a sign.
                    while chars.next_if(char::is_ascii_digit).is_some() {}
                    continue;
                }
                let mut last = if maria { 'M' } else { ' ' };
                for inner in chars.by_ref() {
                    if last == '*' && inner == '/' {
                        break;
                    }
                    last = inner;
                }
            }
            // A number with a point or an exponent ends where it ends: `1.5FOR` is a number and a keyword. After a dot it is a name.
            _ if c.is_ascii_digit() && out.last() != Some(&Token::Dot) => {
                let mut text = c.to_string();
                while let Some(next) = chars.next_if(char::is_ascii_digit) {
                    text.push(next);
                }
                let mut number = chars.next_if_eq(&'.').is_some();
                while number && chars.next_if(char::is_ascii_digit).is_some() {}
                if exponent(&chars) {
                    number = true;
                    chars.nth(1);
                    while chars.next_if(char::is_ascii_digit).is_some() {}
                }
                if !number && chars.peek().is_some_and(|next| in_word(*next)) {
                    while let Some(next) = chars.next_if(|next| in_word(*next)) {
                        text.push(next.to_ascii_uppercase());
                    }
                    out.push(Token::Word { text, quoted: false });
                } else {
                    out.push(Token::Value);
                }
            }
            _ if in_word(c) => {
                let mut text = c.to_ascii_uppercase().to_string();
                while let Some(next) = chars.next_if(|next| in_word(*next)) {
                    text.push(next.to_ascii_uppercase());
                }
                out.push(Token::Word { text, quoted: false });
            }
            '?' => out.push(Token::Mark),
            '.' => out.push(Token::Dot),
            ',' => out.push(Token::Comma),
            '(' => out.push(Token::Open),
            ')' => out.push(Token::Close),
            _ => out.push(Token::Other),
        }
    }
    out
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
