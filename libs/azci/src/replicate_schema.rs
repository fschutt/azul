//! The table of a source store, made again from its text. A mirror gives the destination a table of the same shape as the source
//! (the column types, the keys that make `INSERT OR REPLACE` replace a row, the defaults). The text of the source is only read: it
//! is cut into words, every word must be one of a small set, and the statement for the destination is written from those words. A
//! statement with another shape (`CREATE TABLE x AS SELECT ...`, a function call as a default, a second table name) gives the
//! destination a table with the columns of the first row.
//!
//! The shape that is read:
//!
//! ```text
//! CREATE TABLE name (
//!   column [TEXT|INTEGER|REAL|BLOB|NUMERIC] [NOT NULL] [PRIMARY KEY] [UNIQUE]
//!          [DEFAULT 'text' | DEFAULT 12 | DEFAULT (datetime('now'))] [CHECK (column IN ('a', 'b'))],
//!   ...,
//!   PRIMARY KEY (column, ...), UNIQUE (column, ...))
//! ```

/// The types of a column.
static TYPES: [&str; 5] = ["TEXT", "INTEGER", "REAL", "BLOB", "NUMERIC"];

/// The longest text read.
const MOST_BYTES: usize = 8 << 10;
/// The most columns and keys of one table.
const MOST_ITEMS: usize = 256;

/// One word of the text.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Word {
    /// A name or a keyword; a name in double quotes is a name, too.
    Name(String),
    /// A text in single quotes (the quotes are cut off).
    Text(String),
    Number(String),
    Open,
    Close,
    Comma,
}

fn words(text: &str) -> Option<Vec<Word>> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        match c {
            ' ' | '\t' => at += 1,
            '(' | ')' | ',' => {
                found.push(match c {
                    '(' => Word::Open,
                    ')' => Word::Close,
                    _ => Word::Comma,
                });
                at += 1;
            }
            '\'' | '"' => {
                let end = (at + 1..chars.len()).find(|&i| chars[i] == c)?;
                let inside: String = chars[at + 1..end].iter().collect();
                // a plain text only: an escaped quote, a control character or a second quote inside makes another shape
                if inside.chars().any(|k| k.is_control() || k == '\'' || k == '"' || k == '\\') {
                    return None;
                }
                // `''` and `""` are escapes of the quote itself: a second quote right after the first one
                if chars.get(end + 1) == Some(&c) {
                    return None;
                }
                found.push(if c == '\'' { Word::Text(inside) } else { Word::Name(inside) });
                at = end + 1;
            }
            c if c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-' || c == '+' => {
                let end = (at..chars.len()).find(|&i| !(chars[i].is_ascii_alphanumeric() || "_.-+".contains(chars[i]))).unwrap_or(chars.len());
                let word: String = chars[at..end].iter().collect();
                if is_number(&word) {
                    found.push(Word::Number(word));
                } else if word.chars().all(|k| k.is_ascii_alphanumeric() || k == '_') {
                    found.push(Word::Name(word));
                } else {
                    return None;
                }
                at = end;
            }
            _ => return None,
        }
    }
    Some(found)
}

/// A number of the shapes that the schema text allows (an exponent is left out): an optional sign, digits, and a point with digits behind it (`-3`, `1.5`, `.5`).
fn is_number(word: &str) -> bool {
    let rest = word.strip_prefix(['+', '-']).unwrap_or(word);
    let digits = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit());
    match rest.split_once('.') {
        Some((whole, fraction)) => (whole.is_empty() || digits(whole)) && digits(fraction),
        None => digits(rest),
    }
}

/// A name of a table or a column: one or more letters, digits or underscores, and only those.
fn is_plain(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The names, each in double quotes (a plain name holds letters, digits and underscores only), joined by commas.
fn quoted(names: &[String]) -> String {
    names.iter().map(|name| format!("\"{name}\"")).collect::<Vec<_>>().join(", ")
}

struct Reader {
    words: Vec<Word>,
    at: usize,
}

impl Reader {
    fn peek(&self) -> Option<&Word> {
        self.words.get(self.at)
    }

    fn next(&mut self) -> Option<Word> {
        let word = self.words.get(self.at).cloned();
        self.at += 1;
        word
    }

    /// The keyword `word` (any case) comes next: it is taken.
    fn keyword(&mut self, word: &str) -> bool {
        let is = matches!(self.peek(), Some(Word::Name(name)) if name.eq_ignore_ascii_case(word));
        if is {
            self.at += 1;
        }
        is
    }

    fn expect(&mut self, wanted: &Word) -> Option<()> {
        (self.next().as_ref() == Some(wanted)).then_some(())
    }

    /// A plain name.
    fn name(&mut self) -> Option<String> {
        match self.next()? {
            Word::Name(name) if is_plain(&name) => Some(name),
            _ => None,
        }
    }

    /// `( name, name )`
    fn names(&mut self) -> Option<Vec<String>> {
        self.expect(&Word::Open)?;
        let mut names = vec![self.name()?];
        while self.peek() == Some(&Word::Comma) {
            self.at += 1;
            names.push(self.name()?);
            if names.len() > MOST_ITEMS {
                return None;
            }
        }
        self.expect(&Word::Close)?;
        Some(names)
    }

    /// A text or a number, as it is written in a statement.
    fn value(&mut self) -> Option<String> {
        match self.next()? {
            Word::Text(text) => Some(format!("'{text}'")),
            Word::Number(number) => Some(number),
            _ => None,
        }
    }
}

/// The columns of the table after the name, as the destination makes them, or `None` when the text has another shape. `name` is the
/// name of the table the destination makes; the text must name the same table.
pub fn rebuilt(name: &str, schema: &str) -> Option<String> {
    if schema.len() > MOST_BYTES || !is_plain(name) {
        return None;
    }
    let mut read = Reader { words: words(schema)?, at: 0 };
    if !read.keyword("CREATE") || !read.keyword("TABLE") {
        return None;
    }
    if read.keyword("IF") {
        if !read.keyword("NOT") || !read.keyword("EXISTS") {
            return None;
        }
    }
    if read.name()? != name {
        return None;
    }
    read.expect(&Word::Open)?;
    let mut columns: Vec<String> = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    loop {
        if parts.len() >= MOST_ITEMS {
            return None;
        }
        if read.keyword("PRIMARY") {
            if !read.keyword("KEY") {
                return None;
            }
            let keys = read.names()?;
            if !keys.iter().all(|k| columns.contains(k)) {
                return None;
            }
            parts.push(format!("PRIMARY KEY ({})", quoted(&keys)));
        } else if read.keyword("UNIQUE") {
            let keys = read.names()?;
            if !keys.iter().all(|k| columns.contains(k)) {
                return None;
            }
            parts.push(format!("UNIQUE ({})", quoted(&keys)));
        } else {
            let column = read.name()?;
            if columns.contains(&column) {
                return None;
            }
            let mut text = quoted(std::slice::from_ref(&column));
            for kind in TYPES {
                if read.keyword(kind) {
                    text = format!("{text} {kind}");
                    break;
                }
            }
            loop {
                if read.keyword("NOT") {
                    if !read.keyword("NULL") {
                        return None;
                    }
                    text.push_str(" NOT NULL");
                } else if read.keyword("PRIMARY") {
                    if !read.keyword("KEY") {
                        return None;
                    }
                    text.push_str(" PRIMARY KEY");
                } else if read.keyword("UNIQUE") {
                    text.push_str(" UNIQUE");
                } else if read.keyword("DEFAULT") {
                    if read.peek() == Some(&Word::Open) {
                        // the one expression that the tools table uses: (datetime('now'))
                        read.at += 1;
                        if !read.keyword("datetime") {
                            return None;
                        }
                        read.expect(&Word::Open)?;
                        if read.next()? != Word::Text("now".to_string()) {
                            return None;
                        }
                        read.expect(&Word::Close)?;
                        read.expect(&Word::Close)?;
                        text.push_str(" DEFAULT (datetime('now'))");
                    } else {
                        text.push_str(&format!(" DEFAULT {}", read.value()?));
                    }
                } else if read.keyword("CHECK") {
                    read.expect(&Word::Open)?;
                    if read.name()? != column || !read.keyword("IN") {
                        return None;
                    }
                    read.expect(&Word::Open)?;
                    let mut values = vec![read.value()?];
                    while read.peek() == Some(&Word::Comma) {
                        read.at += 1;
                        values.push(read.value()?);
                        if values.len() > MOST_ITEMS {
                            return None;
                        }
                    }
                    read.expect(&Word::Close)?;
                    read.expect(&Word::Close)?;
                    text.push_str(&format!(" CHECK ({} IN ({}))", quoted(std::slice::from_ref(&column)), values.join(", ")));
                } else {
                    break;
                }
            }
            columns.push(column);
            parts.push(text);
        }
        match read.next()? {
            Word::Comma => {}
            Word::Close => break,
            _ => return None,
        }
    }
    // the closing bracket ends the text (a table option after it and a second statement are other shapes)
    if read.peek().is_some() || columns.is_empty() {
        return None;
    }
    Some(format!("{name} ({})", parts.join(", ")))
}

#[cfg(test)]
#[path = "replicate_schema_test.rs"]
mod tests;
