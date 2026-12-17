//! The text of the Markdown form of a deck: how runs, paragraphs, notes and values are written so
//! that the reader (`md_read.rs`) gets the same back, and text that only looks like Markdown stays
//! text. Plain Rust (no azul types).
//!
//! The inline form is the one AzWriter writes: `**bold**`, `*italic*`, `~~strike~~`,
//! `<u>underline</u>`; a character that Markdown would read as syntax has a backslash before it.

use crate::model::Run;

/// `text` with every character Markdown would read as inline syntax escaped. A line end becomes a
/// space (a paragraph of a slide is one line).
#[must_use]
pub fn escape_inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '\\' | '*' | '_' | '`' | '[' | ']' | '~' | '<' => {
                out.push('\\');
                out.push(c);
            }
            '&' if chars.get(i + 1).is_some_and(|n| n.is_ascii_alphanumeric() || *n == '#') => {
                out.push_str("\\&");
            }
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// `line` (inline escaped) with what the start of a line would read as block syntax escaped: a
/// heading mark, a quote, a list mark, a setext underline, a table bar, a list number, the fence of
/// a div (`:::`), Slidev's column marks (`::right::`). Leading blanks are dropped (four of them make a code block).
#[must_use]
pub fn escape_line_start(line: &str) -> String {
    let line = line.trim_start_matches([' ', '\t']);
    let mut chars = line.chars();
    match chars.next() {
        Some('#' | '>' | '-' | '+' | '=' | '|') => format!("\\{line}"),
        Some(':') if line.starts_with(":::") || line.starts_with("::right::") || line.starts_with("::left::") => {
            format!("\\{line}")
        }
        Some(c) if c.is_ascii_digit() => {
            let digits = line.chars().take_while(char::is_ascii_digit).count();
            let rest = &line[digits..];
            if rest.starts_with(". ") || rest.starts_with(") ") || rest == "." || rest == ")" {
                format!("{}\\{rest}", &line[..digits])
            } else {
                line.to_string()
            }
        }
        _ => line.to_string(),
    }
}

/// The emphasis markers, outermost first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Marker {
    Bold,
    Italic,
    Strike,
    Underline,
}

impl Marker {
    const ORDER: [Self; 4] = [Self::Bold, Self::Italic, Self::Strike, Self::Underline];

    const fn open(self) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Strike => "~~",
            Self::Underline => "<u>",
        }
    }

    const fn close(self) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Strike => "~~",
            Self::Underline => "</u>",
        }
    }

    const fn on(self, run: &Run) -> bool {
        match self {
            Self::Bold => run.bold,
            Self::Italic => run.italic,
            Self::Strike => run.strike,
            Self::Underline => run.underline,
        }
    }
}

/// The runs of one paragraph as inline Markdown: markers open in a fixed order and close as late
/// as the runs allow, white space moves outside a marker so that the delimiters stay flanking, and
/// the text is escaped. The result is one line.
#[must_use]
pub fn runs_markdown(runs: &[Run]) -> String {
    let mut out = String::new();
    let mut open: Vec<Marker> = Vec::new();
    let mut pending = String::new();
    for run in runs {
        let text = run.text.as_str();
        let trimmed_start = text.trim_start();
        let lead = &text[..text.len() - trimmed_start.len()];
        let core = trimmed_start.trim_end();
        let trail = &trimmed_start[core.len()..];
        // close every marker from the first one this run lacks
        if let Some(at) = open.iter().position(|m| !m.on(run)) {
            while open.len() > at {
                if let Some(m) = open.pop() {
                    out.push_str(m.close());
                }
            }
        }
        out.push_str(&escape_inline(&pending));
        pending.clear();
        out.push_str(&escape_inline(lead));
        if core.is_empty() {
            continue;
        }
        for m in Marker::ORDER {
            if m.on(run) && !open.contains(&m) {
                out.push_str(m.open());
                open.push(m);
            }
        }
        out.push_str(&escape_inline(core));
        pending.push_str(trail);
    }
    while let Some(m) = open.pop() {
        out.push_str(m.close());
    }
    out.push_str(&escape_inline(&pending));
    out
}

/// The runs of one paragraph with HTML tags for the marks (`<b>`, `<i>`, `<s>`, `<u>`): the form for
/// the paragraphs where the Markdown marks cannot stand (a mark next to a punctuation mark that
/// has a letter on its other side is no emphasis in CommonMark).
#[must_use]
pub fn runs_tags(runs: &[Run]) -> String {
    let mut out = String::new();
    for run in runs.iter().filter(|r| !r.text.is_empty()) {
        let marks = [(run.bold, "b"), (run.italic, "i"), (run.strike, "s"), (run.underline, "u")];
        for (on, tag) in marks {
            if on {
                out.push('<');
                out.push_str(tag);
                out.push('>');
            }
        }
        out.push_str(&escape_inline(&run.text));
        for (on, tag) in marks.iter().rev() {
            if *on {
                out.push_str("</");
                out.push_str(tag);
                out.push('>');
            }
        }
    }
    out
}

/// Whether `text`, standing as a paragraph, is read as `runs` (their neighbours merged and the ends
/// trimmed, as the reader gives them).
fn reads_back(text: &str, runs: &[Run]) -> bool {
    let want = crate::md_read::clean(runs.to_vec());
    let lines = vec![escape_line_start(text)];
    let mut tally = crate::md_read::Tally::default();
    let items = crate::md_read::read(&lines, &mut tally);
    match (items.as_slice(), want.is_empty()) {
        ([], true) => true,
        ([crate::md_read::Item::Para(p)], false) => p.runs == want,
        _ => false,
    }
}

/// The runs of one paragraph as inline Markdown that reads back as the same runs: the Markdown
/// marks where they work, else HTML tags. The result is one line.
#[must_use]
pub fn inline_markdown(runs: &[Run]) -> String {
    let marked = runs_markdown(runs);
    if !runs.iter().any(|r| r.bold || r.italic || r.strike || r.underline) || reads_back(&marked, runs) {
        return marked;
    }
    runs_tags(runs)
}

/// A heading's text: the runs, with a closing `#` escaped (it would be read as the heading's
/// closing sequence) and a closing `}` escaped when it would close attributes.
#[must_use]
pub fn heading_markdown(runs: &[Run]) -> String {
    let text = inline_markdown(runs);
    let text = match text.strip_suffix('#') {
        Some(head) if !head.ends_with('\\') => format!("{head}\\#"),
        _ => text,
    };
    // a closing `{...}` that holds attributes would be read as the heading's attributes
    let plain: String = runs.iter().map(|r| r.text.as_str()).collect();
    match text.strip_suffix('}') {
        Some(head) if crate::md_read::trailing_attrs(&plain).is_some() => format!("{head}\\}}"),
        _ => text,
    }
}

/// The text of a table cell: escaped, one line, the bar escaped.
#[must_use]
pub fn cell_markdown(text: &str) -> String {
    escape_inline(text).replace('|', "\\|")
}

/// A link or picture destination: bare, or in `<...>` when it holds blanks or parentheses.
#[must_use]
pub fn destination(url: &str) -> String {
    if url.is_empty() || url.contains([' ', '(', ')', '<', '>', '\t']) {
        format!("<{}>", url.replace('<', "%3C").replace('>', "%3E"))
    } else {
        url.to_string()
    }
}

/// A value of the front matter or of a directive as a line of YAML: plain when it is safe, else
/// in double quotes with `\"` and `\\`.
#[must_use]
pub fn yaml_value(text: &str) -> String {
    let one_line: String = text.chars().map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c }).collect();
    let plain_ok = !one_line.is_empty()
        && one_line == one_line.trim()
        && !one_line.contains(": ")
        && !one_line.contains(" #")
        && !one_line.ends_with(':')
        && !one_line.starts_with(|c: char| {
            matches!(c, '"' | '\'' | '#' | '&' | '*' | '!' | '|' | '>' | '%' | '@' | '`' | '{' | '}' | '[' | ']' | ',' | '?' | '-' | ':')
        });
    if plain_ok {
        one_line
    } else {
        format!("\"{}\"", one_line.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// Reads one YAML value written by [`yaml_value`] (or by another tool): a double or single quoted
/// string, or a plain one with a trailing comment cut off.
#[must_use]
pub fn read_yaml_value(raw: &str) -> String {
    let raw = raw.trim();
    if let Some(inner) = raw.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => {}
                },
                '"' => break,
                c => out.push(c),
            }
        }
        out
    } else if let Some(inner) = raw.strip_prefix('\'') {
        let mut out = String::new();
        let mut chars = inner.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    out.push('\'');
                    chars.next();
                } else {
                    break;
                }
            } else {
                out.push(c);
            }
        }
        out
    } else {
        match raw.find(" #") {
            Some(at) => raw[..at].trim_end().to_string(),
            None => raw.to_string(),
        }
    }
}

/// The value of a directive in an HTML comment: what stands after the colon, in quotes or not (a
/// comment has no trailing comments, so a `#` is a colour).
#[must_use]
pub fn read_directive_value(raw: &str) -> String {
    let raw = raw.trim();
    if raw.starts_with('"') || raw.starts_with('\'') {
        read_yaml_value(raw)
    } else {
        raw.to_string()
    }
}

/// Whether a line is `key: value` (or `key:`), as a YAML mapping line or a directive reads: a key
/// of letters, digits, `-`, `_` and `.`, a colon, then a blank or the end.
#[must_use]
pub fn looks_like_key_value(line: &str) -> bool {
    let line = line.trim();
    let Some(colon) = line.find(':') else {
        return false;
    };
    let key = &line[..colon];
    let rest = &line[colon + 1..];
    !key.is_empty()
        && key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && (rest.is_empty() || rest.starts_with([' ', '\t']))
}

/// The text of a note as it stands in a comment: a `-->` in it would close the comment, so it is
/// written `--&gt;` (and a `&gt;` or `&amp;` already there gets one more `&amp;`, so that the
/// reader gives back exactly the text).
#[must_use]
pub fn notes_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(tail) = rest.strip_prefix("&gt;") {
            out.push_str("&amp;gt;");
            rest = tail;
        } else if let Some(tail) = rest.strip_prefix("&amp;") {
            out.push_str("&amp;amp;");
            rest = tail;
        } else if let Some(tail) = rest.strip_prefix("-->") {
            out.push_str("--&gt;");
            rest = tail;
        } else {
            let mut chars = rest.chars();
            if let Some(c) = chars.next() {
                out.push(c);
            }
            rest = chars.as_str();
        }
    }
    out
}

/// The text of a note read back from a comment: the inverse of [`notes_escape`].
#[must_use]
pub fn notes_unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(tail) = rest.strip_prefix("--&gt;") {
            out.push_str("-->");
            rest = tail;
        } else if let Some(tail) = rest.strip_prefix("&amp;gt;") {
            out.push_str("&gt;");
            rest = tail;
        } else if let Some(tail) = rest.strip_prefix("&amp;amp;") {
            out.push_str("&amp;");
            rest = tail;
        } else {
            let mut chars = rest.chars();
            if let Some(c) = chars.next() {
                out.push(c);
            }
            rest = chars.as_str();
        }
    }
    out
}

/// A number as an attribute value: whole numbers without a fraction.
#[must_use]
pub fn number(value: f32) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1.0e9 {
        format!("{}", value as i64)
    } else if value.is_finite() {
        let text = format!("{value:.3}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        String::from("0")
    }
}

#[cfg(test)]
#[path = "md_text_test.rs"]
mod md_text_test;
