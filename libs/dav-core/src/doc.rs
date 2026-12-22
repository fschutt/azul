//! A vCard or iCalendar text as it is: every line is kept as the server wrote it (its folding, the case of
//! its names, the order of its parameters, a property nobody knows), and only a line that is changed is
//! written anew. `parse(text).to_text() == text`, byte for byte.
//!
//! This is what "loss-free" rests on. The models of the apps know the fields people edit; an edit
//! (`card`, `event`) changes lines here and leaves the others alone.

use azul_pim::content_line::{fold, parse_line, ContentLine};

use crate::limits::{DEPTH_MAX, LINES_MAX, RESOURCE_MAX};

/// Why a text is not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocError {
    /// More bytes than [`RESOURCE_MAX`] or more lines than [`LINES_MAX`].
    TooLarge,
    /// Components nested deeper than [`DEPTH_MAX`].
    TooDeep,
    /// Not UTF-8.
    NotText,
    /// A component that does not end, or an end without its beginning.
    Broken,
    /// No component of the kind that was asked for.
    Missing,
}

impl std::fmt::Display for DocError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            DocError::TooLarge => "the entry is too large",
            DocError::TooDeep => "the entry is nested too deep",
            DocError::NotText => "the entry is not text",
            DocError::Broken => "the entry is broken",
            DocError::Missing => "the entry holds no contact and no event",
        })
    }
}

impl std::error::Error for DocError {}

/// One property line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// The line read.
    pub parsed: ContentLine,
    /// The line as it was written, with its folds and its line end; `None` for a line made here.
    source: Option<String>,
}

impl Line {
    /// A new line.
    #[must_use]
    pub fn new(parsed: ContentLine) -> Line {
        Line { parsed, source: None }
    }

    /// The name, upper case.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.parsed.name
    }

    fn write(&self, out: &mut String) {
        match &self.source {
            Some(source) => out.push_str(source),
            None => {
                out.push_str(&fold(&self.parsed.to_line()));
                out.push_str("\r\n");
            }
        }
    }
}

/// What a component holds, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Line(Line),
    Component(Component),
    /// Text that is no property (an empty line, a stray word): kept as it is.
    Other(String),
}

/// `BEGIN:NAME` to `END:NAME`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component {
    /// Upper case: `VCALENDAR`, `VEVENT`, `VCARD`.
    pub name: String,
    begin: String,
    end: String,
    pub nodes: Vec<Node>,
}

/// A whole text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doc {
    pub nodes: Vec<Node>,
}

/// The bytes a server sent as text. Folds in the middle of a character (some servers count bytes) are
/// taken out first: joined, the character is whole again.
///
/// # Errors
///
/// [`DocError::TooLarge`], [`DocError::NotText`].
pub fn text_of(bytes: &[u8]) -> Result<String, DocError> {
    if bytes.len() > RESOURCE_MAX {
        return Err(DocError::TooLarge);
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok(text.to_string());
    }
    let mut joined: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let fold_len = match &bytes[i..] {
            [b'\r', b'\n', b' ' | b'\t', ..] => 3,
            [b'\n', b' ' | b'\t', ..] => 2,
            _ => 0,
        };
        // a fold with a continuation byte after it cut a character
        if fold_len > 0 && bytes.get(i + fold_len).is_some_and(|b| b & 0xC0 == 0x80) {
            i += fold_len;
            continue;
        }
        joined.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(joined).map_err(|_| DocError::NotText)
}

/// The logical lines of `text`: each with the text it was written as, and unfolded; `None` when there are more than
/// [`LINES_MAX`].
fn logical_lines(text: &str) -> Option<Vec<(String, String)>> {
    let mut out: Vec<(String, String)> = Vec::new();
    for physical in text.split_inclusive('\n') {
        let bare = physical.strip_suffix('\n').unwrap_or(physical);
        let bare = bare.strip_suffix('\r').unwrap_or(bare);
        if let (Some(rest), Some((source, line))) = (bare.strip_prefix([' ', '\t']), out.last_mut()) {
            source.push_str(physical);
            line.push_str(rest);
            continue;
        }
        if out.len() >= LINES_MAX {
            return None;
        }
        out.push((physical.to_string(), bare.to_string()));
    }
    Some(out)
}

impl Component {
    /// A new, empty component.
    #[must_use]
    pub fn new(name: &str) -> Component {
        let name = name.to_ascii_uppercase();
        Component {
            begin: format!("BEGIN:{name}\r\n"),
            end: format!("END:{name}\r\n"),
            name,
            nodes: Vec::new(),
        }
    }

    /// The property lines, in order.
    pub fn lines(&self) -> impl Iterator<Item = &Line> {
        self.nodes.iter().filter_map(|n| match n {
            Node::Line(line) => Some(line),
            _ => None,
        })
    }

    /// The property lines called `name` (upper case).
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a ContentLine> + 'a {
        self.lines().map(|l| &l.parsed).filter(move |l| l.name == name)
    }

    /// The first property line called `name` (upper case).
    #[must_use]
    pub fn first(&self, name: &str) -> Option<&ContentLine> {
        self.lines().map(|l| &l.parsed).find(|l| l.name == name)
    }

    /// The components in this one, in order.
    pub fn components(&self) -> impl Iterator<Item = &Component> {
        self.nodes.iter().filter_map(|n| match n {
            Node::Component(c) => Some(c),
            _ => None,
        })
    }

    /// As [`Component::components`], to change them.
    pub fn components_mut(&mut self) -> impl Iterator<Item = &mut Component> {
        self.nodes.iter_mut().filter_map(|n| match n {
            Node::Component(c) => Some(c),
            _ => None,
        })
    }

    /// Takes out every property line `keep` says no to.
    pub fn retain_lines(&mut self, mut keep: impl FnMut(&ContentLine) -> bool) {
        self.nodes.retain(|n| match n {
            Node::Line(line) => keep(&line.parsed),
            _ => true,
        });
    }

    /// Takes out every component `keep` says no to.
    pub fn retain_components(&mut self, mut keep: impl FnMut(&Component) -> bool) {
        self.nodes.retain(|n| match n {
            Node::Component(c) => keep(c),
            _ => true,
        });
    }

    /// Where a new property line goes: after the last property line, before the first component.
    fn line_end(&self) -> usize {
        self.nodes
            .iter()
            .rposition(|n| matches!(n, Node::Line(_)))
            .map_or_else(
                || self.nodes.iter().position(|n| matches!(n, Node::Component(_))).unwrap_or(self.nodes.len()),
                |i| i + 1,
            )
    }

    /// Adds a property line after the last one.
    pub fn push(&mut self, line: ContentLine) {
        let at = self.line_end();
        self.nodes.insert(at, Node::Line(Line::new(line)));
    }

    /// Puts `line` in the place of the first property with its name and takes out the others of that
    /// name; adds it when there is none. A line that says the same as before is left as it was written.
    pub fn set(&mut self, line: ContentLine) {
        let name = line.name.clone();
        let mut line = Some(line);
        let mut nodes = Vec::with_capacity(self.nodes.len());
        for node in std::mem::take(&mut self.nodes) {
            match node {
                Node::Line(old) if old.parsed.name == name => {
                    if let Some(new) = line.take() {
                        nodes.push(Node::Line(if old.parsed == new { old } else { Line::new(new) }));
                    }
                }
                other => nodes.push(other),
            }
        }
        self.nodes = nodes;
        if let Some(line) = line {
            self.push(line);
        }
    }

    /// Takes out every property called `name` (upper case).
    pub fn remove(&mut self, name: &str) {
        self.retain_lines(|l| l.name != name);
    }

    fn write(&self, out: &mut String) {
        out.push_str(&self.begin);
        write_nodes(&self.nodes, out);
        out.push_str(&self.end);
    }

    /// The component as text.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }
}

fn write_nodes(nodes: &[Node], out: &mut String) {
    for node in nodes {
        // The last line of a text may have no line end: what follows it starts a line of its own.
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str("\r\n");
        }
        match node {
            Node::Line(line) => line.write(out),
            Node::Component(component) => component.write(out),
            Node::Other(text) => out.push_str(text),
        }
    }
}

impl Doc {
    /// Reads a text.
    ///
    /// # Errors
    ///
    /// Too large, too deep, or a component without its end.
    pub fn parse(text: &str) -> Result<Doc, DocError> {
        if text.len() > RESOURCE_MAX {
            return Err(DocError::TooLarge);
        }
        let lines = logical_lines(text).ok_or(DocError::TooLarge)?;
        let mut open: Vec<Component> = Vec::new();
        let mut top: Vec<Node> = Vec::new();
        for (source, line) in lines {
            let node = match parse_line(&line) {
                Ok(parsed) if parsed.name == "BEGIN" && parsed.group.is_none() => {
                    if open.len() >= DEPTH_MAX {
                        return Err(DocError::TooDeep);
                    }
                    let name = parsed.value.trim().to_ascii_uppercase();
                    open.push(Component { begin: source, ..Component::new(&name) });
                    continue;
                }
                Ok(parsed) if parsed.name == "END" && parsed.group.is_none() => {
                    let Some(mut done) = open.pop() else {
                        return Err(DocError::Broken);
                    };
                    if done.name != parsed.value.trim().to_ascii_uppercase() {
                        return Err(DocError::Broken);
                    }
                    done.end = source;
                    Node::Component(done)
                }
                Ok(parsed) => Node::Line(Line { parsed, source: Some(source) }),
                Err(_) => Node::Other(source),
            };
            match open.last_mut() {
                Some(component) => component.nodes.push(node),
                None => top.push(node),
            }
        }
        if !open.is_empty() {
            return Err(DocError::Broken);
        }
        Ok(Doc { nodes: top })
    }

    /// The text.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        write_nodes(&self.nodes, &mut out);
        out
    }

    /// The first component called `name` (upper case) at the top.
    #[must_use]
    pub fn root(&self, name: &str) -> Option<&Component> {
        self.nodes.iter().find_map(|n| match n {
            Node::Component(c) if c.name == name => Some(c),
            _ => None,
        })
    }

    /// As [`Doc::root`], to change it.
    #[must_use]
    pub fn root_mut(&mut self, name: &str) -> Option<&mut Component> {
        self.nodes.iter_mut().find_map(|n| match n {
            Node::Component(c) if c.name == name => Some(c),
            _ => None,
        })
    }
}

#[cfg(test)]
#[path = "doc_test.rs"]
mod doc_test;
