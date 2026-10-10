//! The tables and columns of a schema file (iso/schema/control.sql, tax.sql), read from its
//! `create table` statements (REVIEW-AZCTL-2026-10 D11): the one list `azctl db` shows, the
//! migrations are checked against and the GUI's Database page lists. The files' own comments
//! (`-- ...` on the line of a table or a column) become their descriptions.

/// A column as the schema declares it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Column {
    pub name: String,
    /// The declared type (`integer`, `text`, `blob`, ...; empty when none is given).
    pub ty: String,
    pub primary_key: bool,
    pub not_null: bool,
    /// The `default` as written (`2`, `'local'`).
    pub default: Option<String>,
    pub comment: Option<String>,
}

/// A table as the schema declares it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Table {
    pub name: String,
    pub comment: Option<String>,
    pub columns: Vec<Column>,
}

impl Table {
    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.name == name)
    }
}

/// The words that start a table constraint instead of a column.
const CONSTRAINTS: [&str; 5] = ["primary", "unique", "check", "constraint", "foreign"];

/// Every `create table` of `sql`, in order. Indexes, triggers and other statements are skipped;
/// a statement that does not parse is skipped too (the schema is ours: the tests read both files).
pub fn tables(sql: &str) -> Vec<Table> {
    let mut out = Vec::new();
    // the statement being read: its name, its comment, and its body's lines (code, comment)
    let mut open: Option<(String, Option<String>, Vec<(String, Option<String>)>, i32)> = None;
    for raw in sql.lines() {
        let (code, comment) = split_comment(raw);
        if let Some((name, table_comment, mut body, mut depth)) = open.take() {
            depth += paren_depth(code);
            body.push((code.to_string(), comment));
            if depth <= 0 {
                out.push(table_of(name, table_comment, &body));
            } else {
                open = Some((name, table_comment, body, depth));
            }
            continue;
        }
        let lower = code.to_ascii_lowercase();
        let Some(at) = lower.find("create table") else {
            continue;
        };
        let rest = lower.get(at + "create table".len()..).unwrap_or("");
        let rest = rest.trim_start();
        let rest = rest
            .strip_prefix("if not exists")
            .map(str::trim_start)
            .unwrap_or(rest);
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if name.is_empty() {
            continue;
        }
        // the body starts after the first `(` of the statement
        let Some(paren) = code.find('(') else {
            continue;
        };
        let first = code.get(paren + 1..).unwrap_or("").to_string();
        let depth = 1 + paren_depth(&first);
        let body = vec![(first, None)];
        if depth <= 0 {
            out.push(table_of(name, comment, &body));
        } else {
            open = Some((name, comment, body, depth));
        }
    }
    out
}

/// A line's code and its `-- comment` (outside quotes).
fn split_comment(line: &str) -> (&str, Option<String>) {
    let mut quoted = false;
    let mut prev_dash = false;
    for (i, c) in line.char_indices() {
        match c {
            '\'' => {
                quoted = !quoted;
                prev_dash = false;
            }
            '-' if !quoted && prev_dash => {
                let code = line.get(..i.saturating_sub(1)).unwrap_or(line);
                let comment = line.get(i + 1..).unwrap_or("").trim();
                let comment = (!comment.is_empty()).then(|| comment.to_string());
                return (code, comment);
            }
            '-' => prev_dash = !quoted,
            _ => prev_dash = false,
        }
    }
    (line, None)
}

/// `(` minus `)` outside quotes.
fn paren_depth(code: &str) -> i32 {
    let mut quoted = false;
    let mut d = 0;
    for c in code.chars() {
        match c {
            '\'' => quoted = !quoted,
            '(' if !quoted => d += 1,
            ')' if !quoted => d -= 1,
            _ => {}
        }
    }
    d
}

/// The table of a statement's body lines (from after its first `(` to its closing `)`).
fn table_of(name: String, comment: Option<String>, body: &[(String, Option<String>)]) -> Table {
    // the definitions, split at the commas of depth 0; each remembers the comment of its line
    let mut parts: Vec<(String, Option<String>)> = Vec::new();
    let mut cur = String::new();
    let mut cur_comment: Option<String> = None;
    let mut depth = 0i32;
    let mut quoted = false;
    'lines: for (code, line_comment) in body {
        let mut started_here = cur.trim().is_empty();
        if started_here {
            cur_comment = line_comment.clone();
        }
        for c in code.chars() {
            match c {
                '\'' => quoted = !quoted,
                '(' if !quoted => depth += 1,
                ')' if !quoted => {
                    if depth == 0 {
                        // the statement's closing parenthesis
                        parts.push((std::mem::take(&mut cur), cur_comment.take()));
                        break 'lines;
                    }
                    depth -= 1;
                }
                ',' if !quoted && depth == 0 => {
                    parts.push((std::mem::take(&mut cur), cur_comment.take()));
                    started_here = true;
                    cur_comment = line_comment.clone();
                    continue;
                }
                _ => {}
            }
            if started_here && !c.is_whitespace() {
                started_here = false;
            }
            cur.push(c);
        }
        cur.push(' ');
        // a definition that ends on a later line keeps the comment of the line it started on,
        // unless it had none
        if cur_comment.is_none() {
            cur_comment = line_comment.clone();
        }
    }
    let mut columns = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    for (def, comment) in parts {
        let def = def.trim();
        if def.is_empty() {
            continue;
        }
        let lower = def.to_ascii_lowercase();
        let first: String = lower
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if CONSTRAINTS.contains(&first.as_str()) {
            if first == "primary" {
                if let (Some(a), Some(b)) = (lower.find('('), lower.rfind(')')) {
                    if let Some(list) = lower.get(a + 1..b) {
                        keys.extend(list.split(',').map(|k| k.trim().to_string()));
                    }
                }
            }
            continue;
        }
        let words: Vec<&str> = def.split_whitespace().collect();
        let Some(col) = words.first() else {
            continue;
        };
        let ty = words
            .get(1)
            .filter(|w| {
                let w = w.to_ascii_lowercase();
                !matches!(
                    w.as_str(),
                    "primary" | "not" | "null" | "default" | "references" | "unique" | "check"
                )
            })
            .map(|w| w.to_ascii_lowercase())
            .unwrap_or_default();
        let default = words
            .iter()
            .position(|w| w.eq_ignore_ascii_case("default"))
            .and_then(|i| words.get(i + 1))
            .map(|w| w.to_string());
        columns.push(Column {
            name: col.to_string(),
            ty,
            primary_key: lower.contains("primary key"),
            not_null: lower.contains("not null"),
            default,
            comment,
        });
    }
    for c in &mut columns {
        if keys.iter().any(|k| *k == c.name) {
            c.primary_key = true;
        }
    }
    Table {
        name,
        comment,
        columns,
    }
}
