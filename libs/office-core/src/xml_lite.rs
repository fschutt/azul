//! A tolerant reader of the tags of an XML text, for the first look at a part.
//!
//! The first picture of a document comes from the first few kilobytes of its largest part, long before a parser could have read the
//! whole of it. This is the small tool for that look: it walks the tags of a text, reads the attributes of one, and decodes the
//! entities of a piece of text. It checks nothing: a text that is no XML gives tags that mean nothing, and never a panic. The
//! readers that open the whole document stay the real parsers.

use std::borrow::Cow;

/// One tag of an XML text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tag<'a> {
    /// The name with its prefix (`w:p`, `c`), without the slash of a closing tag.
    pub name: &'a str,
    /// The whole tag, `<c r="A1" s="2">`.
    pub text: &'a str,
    /// The position of its `<`.
    pub start: usize,
    /// The position after its `>`.
    pub end: usize,
    /// `</name>`.
    pub closing: bool,
    /// `<name .../>`.
    pub empty: bool,
}

/// The first tag at or after `from`. Comments, processing instructions, declarations and CDATA sections are skipped.
#[must_use]
pub fn next_tag(xml: &str, from: usize) -> Option<Tag<'_>> {
    let mut at = from;
    loop {
        at += xml.get(at..)?.find('<')?;
        let rest = xml.get(at..)?;
        if rest.starts_with("<!--") {
            // the two dashes that begin a comment do not end it: `<!-->` is still open
            at += rest[4..].find("-->").map_or(rest.len(), |i| 4 + i + 3);
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            at += rest.find("]]>").map_or(rest.len(), |i| i + 3);
            continue;
        }
        if rest.starts_with("<?") {
            at += rest.find("?>").map_or(rest.len(), |i| i + 2);
            continue;
        }
        if rest.starts_with("<!") {
            at += rest.find('>').map_or(rest.len(), |i| i + 1);
            continue;
        }
        let close = tag_end(rest)?;
        let text = &rest[..=close];
        let inner = &text[1..text.len() - 1];
        let closing = inner.starts_with('/');
        let empty = inner.ends_with('/');
        let name_part = inner.trim_start_matches('/');
        let name_end = name_part.find(|c: char| c.is_ascii_whitespace() || c == '/').unwrap_or(name_part.len());
        return Some(Tag { name: &name_part[..name_end], text, start: at, end: at + close + 1, closing, empty });
    }
}

/// The deepest element nesting [`balance`] follows before it calls a text hostile.
const MAX_BALANCE_DEPTH: usize = 4_096;

/// Whether every start tag of `xml` has its own end tag, in order: the one check of a text's shape that decides whether a reader that
/// is built to wait for an end tag (and some are, without a way out at the end of the text) may be given it.
///
/// # Errors
/// What is wrong with the first thing that is: an element that is never closed, an end tag that closes another element or none, a text
/// that ends inside a tag, or nesting deeper than any file has.
pub fn balance(xml: &str) -> Result<(), String> {
    let mut open: Vec<&str> = Vec::new();
    let mut at = 0;
    while let Some(tag) = next_tag(xml, at) {
        at = tag.end;
        if tag.empty {
            continue;
        }
        if tag.closing {
            match open.pop() {
                Some(name) if name == tag.name => {}
                Some(name) => return Err(format!("{name} is closed by {}", tag.name)),
                None => return Err(format!("{} closes nothing", tag.name)),
            }
        } else if open.len() >= MAX_BALANCE_DEPTH {
            return Err(format!("{} is nested more than {MAX_BALANCE_DEPTH} deep", tag.name));
        } else {
            open.push(tag.name);
        }
    }
    // what is left after the last tag may be text, but not the start of another tag
    if xml.get(at..).is_some_and(|rest| rest.contains('<')) {
        return Err("the text ends inside a tag".to_string());
    }
    match open.last() {
        None => Ok(()),
        Some(name) => Err(format!("{name} is not closed")),
    }
}

/// The position of the `>` that ends the tag at the start of `rest`; a `>` inside a quoted value does not count.
fn tag_end(rest: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (i, b) in rest.bytes().enumerate().skip(1) {
        match (quote, b) {
            (Some(q), b) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'>') => return Some(i),
            (None, _) => {}
        }
    }
    None
}

/// The attributes of a tag's text in their order, name and value, the values still escaped. It ends at the first thing that is no attribute.
pub fn attrs(tag: &str) -> impl Iterator<Item = (&str, &str)> {
    let start = tag.find(|c: char| c.is_ascii_whitespace()).unwrap_or(tag.len());
    let mut rest = &tag[start..];
    std::iter::from_fn(move || {
        let (name, after) = rest.split_once('=')?;
        let value = after.trim_start();
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, behind) = value[1..].split_once(quote)?;
        rest = behind;
        Some((name.trim(), value))
    })
}

/// The value of the attribute `name` of a tag's text (`attr(r#"<c r="A1" s="2">"#, "r")` is `A1`), still escaped.
#[must_use]
pub fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    attrs(tag).find(|(of, _)| *of == name).map(|(_, value)| value)
}

/// The attribute `name` decoded, `None` when the tag has none.
#[must_use]
pub fn attr_text(tag: &str, name: &str) -> Option<String> {
    attr(tag, name).map(|v| unescape(v).into_owned())
}

/// The attribute `name` as a number.
#[must_use]
pub fn attr_f64(tag: &str, name: &str) -> Option<f64> {
    attr(tag, name)?.trim().parse().ok()
}

/// The attribute `name` as a whole number.
#[must_use]
pub fn attr_u32(tag: &str, name: &str) -> Option<u32> {
    attr(tag, name)?.trim().parse().ok()
}

/// Whether the attribute `name` is on: `1`, `true`, `on`.
#[must_use]
pub fn attr_on(tag: &str, name: &str) -> bool {
    attr(tag, name).is_some_and(|v| matches!(v.trim(), "1" | "true" | "on"))
}

/// `text` with the five named entities and the numeric ones decoded; what is not an entity stays as it is.
#[must_use]
pub fn unescape(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let Some(semi) = after.find(';').filter(|s| *s <= 10) else {
            out.push('&');
            rest = &after[1..];
            continue;
        };
        let name = &after[1..semi];
        let decoded = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => name
                .strip_prefix("#x")
                .or_else(|| name.strip_prefix("#X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &after[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// The text inside the element that starts at `open` (a tag that is not empty): up to its closing tag of the same name. `None` when
/// the text ends first. A nested element of the same name is not looked for; the first closing tag ends it.
#[must_use]
pub fn inner_text<'a>(xml: &'a str, open: &Tag<'_>) -> Option<&'a str> {
    if open.empty || open.closing {
        return None;
    }
    let close = format!("</{}>", open.name);
    let rest = xml.get(open.end..)?;
    let at = rest.find(&close)?;
    Some(&rest[..at])
}

/// A text with its tags taken out and its entities decoded: what a reader would see of an element's content.
#[must_use]
pub fn plain(xml_fragment: &str) -> String {
    let mut out = String::new();
    let mut rest = xml_fragment;
    while let Some(at) = rest.find('<') {
        out.push_str(&unescape(&rest[..at]));
        match rest[at..].find('>') {
            Some(end) => rest = &rest[at + end + 1..],
            None => return out,
        }
    }
    out.push_str(&unescape(rest));
    out
}

#[cfg(test)]
#[path = "xml_lite_test.rs"]
mod xml_lite_test;
