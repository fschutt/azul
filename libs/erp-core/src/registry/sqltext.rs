//! Small helpers over SQL text: the placeholders, the literals, the top level of a statement.
//!
//! The registry's SQL is plain text with named placeholders (`:name`). The helpers here read it
//! without a parser. A string literal or a quoted identifier is masked first, so that a colon or a
//! keyword inside a literal is never taken for a placeholder or a clause.

/// The text with the inside of every quoted part replaced by `x`, byte for byte: an offset in the
/// masked text is the same offset in the original.
pub(crate) fn mask_literals(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut quote: Option<char> = None;
    for c in sql.chars() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                    out.push(c);
                } else {
                    for _ in 0..c.len_utf8() {
                        out.push('x');
                    }
                }
            }
            None => {
                if c == '\'' || c == '"' || c == '`' {
                    quote = Some(c);
                }
                out.push(c);
            }
        }
    }
    out
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// The names of the `:name` placeholders, in the order they stand in the text (a name that stands
/// twice is listed twice).
pub(crate) fn named_placeholders(sql: &str) -> Vec<String> {
    placeholder_spans(&mask_literals(sql)).into_iter().map(|(_, _, name)| name).collect()
}

/// `(start of the colon, end of the name, name)` of every placeholder of the masked text.
fn placeholder_spans(masked: &str) -> Vec<(usize, usize, String)> {
    let bytes = masked.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let here = bytes.get(i).copied().unwrap_or(0);
        let next = bytes.get(i + 1).copied().unwrap_or(0);
        if here == b':' && is_ident_start(next) {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes.get(end).copied().is_some_and(is_ident) {
                end += 1;
            }
            if let Some(name) = masked.get(start..end) {
                out.push((i, end, name.to_string()));
            }
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

/// Whether the text has a positional `?` outside a literal.
pub(crate) fn has_positional(sql: &str) -> bool {
    mask_literals(sql).contains('?')
}

/// How many positional `?` the text has outside a literal.
pub(crate) fn positional_count(sql: &str) -> usize {
    mask_literals(sql).bytes().filter(|b| *b == b'?').count()
}

/// A statement with its named placeholders replaced by numbered ones (`:a`, `:b`, `:a` becomes
/// `?1`, `?2`, `?1`) and the names in the order of their numbers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Numbered {
    /// The SQL with `?N`.
    pub sql: String,
    /// The name of `?1`, of `?2`, and so on.
    pub names: Vec<String>,
}

/// Numbers the named placeholders of `sql`.
pub(crate) fn number_placeholders(sql: &str) -> Numbered {
    let masked = mask_literals(sql);
    let mut names: Vec<String> = Vec::new();
    let mut out = String::with_capacity(sql.len());
    let mut last = 0;
    for (start, end, name) in placeholder_spans(&masked) {
        out.push_str(sql.get(last..start).unwrap_or_default());
        let at = match names.iter().position(|n| *n == name) {
            Some(at) => at,
            None => {
                names.push(name);
                names.len() - 1
            }
        };
        out.push('?');
        out.push_str(&(at + 1).to_string());
        last = end;
    }
    out.push_str(sql.get(last..).unwrap_or_default());
    Numbered { sql: out, names }
}

/// The offsets of `keyword` (upper case, as written in the pattern) at the top level of the
/// statement, outside parentheses and literals. The keyword must stand between non-identifier
/// characters.
pub(crate) fn top_level_keyword(sql: &str, keyword: &str) -> Vec<usize> {
    let masked = mask_literals(sql).to_ascii_uppercase();
    let bytes = masked.as_bytes();
    let kw = keyword.as_bytes();
    let mut depth: i32 = 0;
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth -= 1;
        } else if depth == 0 && bytes.get(i..i + kw.len()) == Some(kw) {
            let before_ok = i == 0 || !bytes.get(i - 1).copied().is_some_and(is_ident);
            let after_ok = !bytes.get(i + kw.len()).copied().is_some_and(is_ident);
            if before_ok && after_ok {
                out.push(i);
            }
        }
        i += 1;
    }
    out
}

/// The parts of `text` split at `sep`, outside parentheses and literals, as slices of `text`.
pub(crate) fn split_top_level(text: &str, sep: u8) -> Vec<&str> {
    let masked = mask_literals(text);
    let bytes = masked.as_bytes();
    let mut depth: i32 = 0;
    let mut out = Vec::new();
    let mut last = 0;
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'(' {
            depth += 1;
        } else if *b == b')' {
            depth -= 1;
        } else if depth == 0 && *b == sep {
            out.push(text.get(last..i).unwrap_or_default());
            last = i + 1;
        }
    }
    out.push(text.get(last..).unwrap_or_default());
    out
}

/// The offset of the parenthesis that closes the one that opens at `open`.
pub(crate) fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let masked = mask_literals(text);
    let bytes = masked.as_bytes();
    let mut depth: i32 = 0;
    for (i, b) in bytes.iter().enumerate().skip(open) {
        if *b == b'(' {
            depth += 1;
        } else if *b == b')' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

/// The names of the arrays the statement reads with `json_each(:name)`.
pub(crate) fn json_each_params(sql: &str) -> Vec<String> {
    let masked = mask_literals(sql);
    let lower = masked.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(found) = lower.get(from..).and_then(|rest| rest.find("json_each(")) {
        let at = from + found + "json_each(".len();
        let rest = masked.get(at..).unwrap_or_default().trim_start();
        if let Some(after_colon) = rest.strip_prefix(':') {
            let name: String = after_colon.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            if !name.is_empty() {
                out.push(name);
            }
        }
        from = at;
    }
    out
}

/// Whether the statement is a query: it returns rows.
pub(crate) fn returns_rows(sql: &str) -> bool {
    let upper = sql.trim_start().to_ascii_uppercase();
    ["SELECT", "WITH", "VALUES", "PRAGMA", "EXPLAIN"].iter().any(|k| upper.starts_with(k))
}

#[cfg(test)]
#[path = "sqltext_test.rs"]
mod sqltext_test;
