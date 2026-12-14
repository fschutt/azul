//! A scanner of the HTML the generators write: tags with their attributes, closing tags, runs of text, the body of a
//! script or a style, and what the page leaves out of its text (comments, the doctype).
//!
//! It is not an HTML parser. The generators write well-formed markup, and the scanner reads what they write: the
//! name of a tag, its attributes with the byte range of each value, the place where a tag could take one more
//! attribute, and where the text runs are. Every position is a byte offset into the text it was given, always at
//! an ASCII character, so a slice at a position is a slice of valid text.

/// An attribute of a tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attr {
    /// The name, in lower case.
    pub name: String,
    /// The value as written (not decoded), `None` for an attribute with no `=`.
    pub value: Option<String>,
    /// The range of the value in the text, without the quotes. Empty at the place of the attribute when it has none.
    pub vstart: usize,
    pub vend: usize,
}

/// One piece of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ev {
    /// `<name ...>`. `end` is after the `>`. `ins` is where one more attribute goes: the `>` or the `/` of `/>`.
    Open {
        name: String,
        start: usize,
        end: usize,
        ins: usize,
        attrs: Vec<Attr>,
        /// An element that has no closing tag, or a tag written `<name/>`.
        void: bool,
    },
    Close {
        name: String,
        start: usize,
        end: usize,
    },
    /// A run of text between two tags, as written.
    Text { start: usize, end: usize },
    /// The body of a `script` or a `style`.
    Raw { name: String, start: usize, end: usize },
    /// A comment, the doctype, a processing instruction.
    Skip { start: usize, end: usize },
}

/// The elements that have no closing tag.
static VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr",
];

/// The elements whose body is text that is no markup.
static RAW: [&str; 2] = ["script", "style"];

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

/// The place of `</name` (any case) at or after `from`.
fn find_close(src: &str, from: usize, name: &str) -> Option<usize> {
    let bytes = src.as_bytes();
    let want = name.as_bytes();
    let mut i = from;
    while let Some(k) = src[i..].find("</") {
        let at = i + k;
        let tail = &bytes[at + 2..];
        if tail.len() >= want.len() && tail[..want.len()].eq_ignore_ascii_case(want) {
            return Some(at);
        }
        i = at + 2;
    }
    None
}

/// Reads `src` into pieces, in order. The pieces cover the text.
pub fn scan(src: &str) -> Vec<Ev> {
    let b = src.as_bytes();
    let len = b.len();
    let mut out = Vec::new();
    let mut i = 0;
    let mut text_start = 0;
    while i < len {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let next = b.get(i + 1).copied();
        let is_markup = matches!(next, Some(c) if c.is_ascii_alphabetic() || c == b'/' || c == b'!' || c == b'?');
        if !is_markup {
            i += 1;
            continue;
        }
        if text_start < i {
            out.push(Ev::Text { start: text_start, end: i });
        }
        if src[i..].starts_with("<!--") {
            let end = src[i + 4..].find("-->").map_or(len, |k| i + 4 + k + 3);
            out.push(Ev::Skip { start: i, end });
            i = end;
            text_start = i;
            continue;
        }
        if next == Some(b'!') || next == Some(b'?') {
            let end = src[i..].find('>').map_or(len, |k| i + k + 1);
            out.push(Ev::Skip { start: i, end });
            i = end;
            text_start = i;
            continue;
        }
        if next == Some(b'/') {
            let mut j = i + 2;
            while j < len && b[j] != b'>' && !is_space(b[j]) {
                j += 1;
            }
            let name = src[i + 2..j].to_ascii_lowercase();
            let end = src[j..].find('>').map_or(len, |k| j + k + 1);
            out.push(Ev::Close { name, start: i, end });
            i = end;
            text_start = i;
            continue;
        }
        // An opening tag.
        let name_start = i + 1;
        let mut j = name_start;
        while j < len && !is_space(b[j]) && b[j] != b'>' && !(b[j] == b'/' && b.get(j + 1) == Some(&b'>')) {
            j += 1;
        }
        let name = src[name_start..j].to_ascii_lowercase();
        let mut attrs = Vec::new();
        let mut self_closing = false;
        let ins;
        let end;
        loop {
            while j < len && is_space(b[j]) {
                j += 1;
            }
            if j >= len {
                ins = len;
                end = len;
                break;
            }
            if b[j] == b'>' {
                ins = j;
                end = j + 1;
                break;
            }
            if b[j] == b'/' {
                if b.get(j + 1) == Some(&b'>') {
                    self_closing = true;
                    ins = j;
                    end = j + 2;
                    break;
                }
                j += 1;
                continue;
            }
            let attr_start = j;
            while j < len && !is_space(b[j]) && b[j] != b'=' && b[j] != b'>' && !(b[j] == b'/' && b.get(j + 1) == Some(&b'>')) {
                j += 1;
            }
            let attr_name = src[attr_start..j].to_ascii_lowercase();
            while j < len && is_space(b[j]) {
                j += 1;
            }
            if b.get(j) == Some(&b'=') {
                j += 1;
                while j < len && is_space(b[j]) {
                    j += 1;
                }
                match b.get(j) {
                    Some(&q) if q == b'"' || q == b'\'' => {
                        let vstart = j + 1;
                        let vend = src[vstart..].find(q as char).map_or(len, |k| vstart + k);
                        attrs.push(Attr {
                            name: attr_name,
                            value: Some(src[vstart..vend].to_string()),
                            vstart,
                            vend,
                        });
                        j = (vend + 1).min(len);
                    }
                    _ => {
                        let vstart = j;
                        while j < len && !is_space(b[j]) && b[j] != b'>' {
                            j += 1;
                        }
                        attrs.push(Attr {
                            name: attr_name,
                            value: Some(src[vstart..j].to_string()),
                            vstart,
                            vend: j,
                        });
                    }
                }
            } else {
                attrs.push(Attr {
                    name: attr_name,
                    value: None,
                    vstart: j,
                    vend: j,
                });
            }
        }
        let void = self_closing || VOID.contains(&name.as_str());
        let raw = !void && RAW.contains(&name.as_str());
        out.push(Ev::Open {
            name: name.clone(),
            start: i,
            end,
            ins,
            attrs,
            void,
        });
        i = end;
        text_start = i;
        if raw {
            let close = find_close(src, i, &name).unwrap_or(len);
            if i < close {
                out.push(Ev::Raw { name, start: i, end: close });
            }
            i = close;
            text_start = i;
        }
    }
    if text_start < len {
        out.push(Ev::Text { start: text_start, end: len });
    }
    out
}

/// The value of the attribute `name` of an opening tag.
pub fn attr<'a>(attrs: &'a [Attr], name: &str) -> Option<&'a str> {
    attrs.iter().find(|a| a.name == name).and_then(|a| a.value.as_deref())
}

#[cfg(test)]
#[path = "scan_test.rs"]
mod scan_test;
