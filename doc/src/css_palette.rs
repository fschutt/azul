//! A list of declarations that a stylesheet needs under two selectors, written once.
//!
//! The dark colours of the site are set in two places. One is the system preference, a
//! `prefers-color-scheme` block. The other is the choice of the reader, a `data-theme` rule. Both
//! must hold the same declarations, and for a long time they were two copies kept equal by hand.
//!
//! Now the list stands once, between two marker comments. A third marker says where the same list
//! goes again:
//!
//! ```css
//! @media (prefers-color-scheme: dark) {
//!     :root:not([data-theme="light"]) {
//!         /* palette dark: use */
//!     }
//! }
//!
//! :root[data-theme="dark"] {
//!     /* palette dark: begin */
//!     --fl-pg: #1A1A1A;
//!     /* palette dark: end */
//! }
//! ```
//!
//! [`expand`] writes the stylesheet that the visitor gets. The marker lines are gone from it. A
//! `use` marker is replaced by the lines of the list, indented as the marker is. The lines at the
//! place of the list stay as they are. A fourth marker, `/* palette dark: note ... */`, is a line
//! of explanation that does not ship. A stylesheet without markers is returned as it is.
//!
//! Every stylesheet that is read through [`crate::live_templates::get`] is expanded there. The
//! stylesheets that are copied to the site by file name go through [`expanded`] first.

use std::collections::BTreeMap;

/// Every marker starts like this. A line that does not has no marker.
const MARKER: &str = "/* palette ";

/// What a marker line asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Begin,
    End,
    Use,
    Note,
}

/// The name and the request of a marker line, if the line is one. Words after the request are a
/// note for the reader of the source and are not looked at.
fn mark_of(line: &str) -> Result<Option<(&str, Mark)>, String> {
    let Some(rest) = line.trim().strip_prefix(MARKER) else {
        return Ok(None);
    };
    let rest = rest
        .strip_suffix("*/")
        .ok_or_else(|| format!("`{}` does not end in `*/`", line.trim()))?;
    let (name, request) = rest
        .split_once(':')
        .ok_or_else(|| format!("`{}` has no `name: request`", line.trim()))?;
    let mark = match request.split_whitespace().next() {
        Some("begin") => Mark::Begin,
        Some("end") => Mark::End,
        Some("use") => Mark::Use,
        Some("note") => Mark::Note,
        _ => return Err(format!("`{}` asks for none of begin, end, use and note", line.trim())),
    };
    Ok(Some((name.trim(), mark)))
}

/// The leading blanks of a line.
fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// One list: the lines between its markers, and the indent of its `begin` marker.
struct Palette<'a> {
    indent: &'a str,
    lines: Vec<&'a str>,
}

/// The stylesheet with every list written where it is used. `None` when it has no marker.
///
/// A list is cut from the stylesheet at its `begin` and `end` markers, and each of its lines must
/// be indented at least as far as the `begin` marker. At a `use` marker the lines are indented as
/// the marker is. An empty line stays empty. The lines of every list are found first, so a list may
/// be used above the place where it is written.
pub fn expand(css: &str) -> Result<Option<String>, String> {
    if !css.contains(MARKER) {
        return Ok(None);
    }
    let lines: Vec<&str> = css.split_inclusive('\n').collect();
    let at = |n: usize| format!("line {}", n + 1);

    let mut palettes: BTreeMap<&str, Palette> = BTreeMap::new();
    let mut open: Option<(&str, usize, Palette)> = None;
    for (n, line) in lines.iter().enumerate() {
        let mark = mark_of(line).map_err(|e| format!("{}: {e}", at(n)))?;
        match (mark, open.take()) {
            (Some((name, Mark::Begin)), None) => {
                open = Some((name, n, Palette { indent: indent_of(line), lines: Vec::new() }));
            }
            (Some((name, Mark::Begin)), Some((was, from, _))) => {
                return Err(format!(
                    "{}: the list `{name}` begins inside the list `{was}` of {}",
                    at(n),
                    at(from)
                ));
            }
            (Some((name, Mark::End)), Some((was, from, palette))) => {
                if name != was {
                    return Err(format!("{}: `{name}` ends the list `{was}` of {}", at(n), at(from)));
                }
                if palettes.insert(was, palette).is_some() {
                    return Err(format!("{}: the list `{name}` is written twice", at(from)));
                }
            }
            (Some((name, Mark::End)), None) => {
                return Err(format!("{}: the list `{name}` ends and never began", at(n)));
            }
            (Some((name, Mark::Use)), Some((was, from, _))) => {
                return Err(format!(
                    "{}: the list `{name}` is used inside the list `{was}` of {}",
                    at(n),
                    at(from)
                ));
            }
            (Some((_, Mark::Use)), None) => {}
            (Some((_, Mark::Note)), kept) => open = kept,
            (None, Some((was, from, mut palette))) => {
                if !line.trim().is_empty() && !line.starts_with(palette.indent) {
                    return Err(format!(
                        "{}: a line of the list `{was}` is indented less than its `begin` marker",
                        at(n)
                    ));
                }
                palette.lines.push(line);
                open = Some((was, from, palette));
            }
            (None, None) => {}
        }
    }
    if let Some((name, from, _)) = open {
        return Err(format!("{}: the list `{name}` is never ended", at(from)));
    }

    let mut out = String::with_capacity(css.len());
    for (n, line) in lines.iter().enumerate() {
        match mark_of(line).map_err(|e| format!("{}: {e}", at(n)))? {
            None => out.push_str(line),
            Some((_, Mark::Begin | Mark::End | Mark::Note)) => {}
            Some((name, Mark::Use)) => {
                let palette = palettes
                    .get(name)
                    .ok_or_else(|| format!("{}: the list `{name}` is used and never written", at(n)))?;
                let indent = indent_of(line);
                for text in &palette.lines {
                    if text.trim().is_empty() {
                        out.push_str(text);
                    } else {
                        out.push_str(indent);
                        out.push_str(&text[palette.indent.len()..]);
                    }
                }
            }
        }
    }
    Ok(Some(out))
}

/// The stylesheet as the visitor gets it. A stylesheet whose markers are wrong cannot be shipped,
/// so this stops with the reason; the tests of the site stylesheets keep that from happening.
pub fn expanded(css: &str) -> String {
    match expand(css) {
        Ok(Some(text)) => text,
        Ok(None) => css.to_string(),
        Err(e) => panic!("the stylesheet has a wrong palette marker, {e}"),
    }
}

#[cfg(test)]
#[path = "css_palette_test.rs"]
mod css_palette_test;
