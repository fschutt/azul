//! A server's answer to PROPFIND and REPORT (`DAV:multistatus`), read into plain values. The text is a
//! server's: no document type (so no entities), a cap on the nodes and on the depth.

use roxmltree::{Document, Node, ParsingOptions};

use crate::limits::{XML_ATTRS_MAX, XML_DEPTH_MAX, XML_NODES_MAX};

/// The longest namespace that is kept: every element has it.
const NAMESPACE_MAX: usize = 200;
/// The most bytes the properties of one answer may take when it speaks of several addresses at once.
const SHARED_BYTES_MAX: usize = 4 * 1024 * 1024;

/// The namespaces.
pub const DAV: &str = "DAV:";
pub const CARD: &str = "urn:ietf:params:xml:ns:carddav";
pub const CAL: &str = "urn:ietf:params:xml:ns:caldav";
pub const CS: &str = "http://calendarserver.org/ns/";
pub const APPLE: &str = "http://apple.com/ns/ical/";

/// An element with everything in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct El {
    pub ns: String,
    pub name: String,
    pub text: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<El>,
}

impl El {
    fn read(node: Node<'_, '_>, depth: usize) -> El {
        let mut el = El {
            ns: node.tag_name().namespace().filter(|ns| ns.len() <= NAMESPACE_MAX).unwrap_or("?").to_string(),
            name: node.tag_name().name().to_string(),
            attrs: node.attributes().map(|a| (a.name().to_string(), a.value().to_string())).collect(),
            ..El::default()
        };
        for child in node.children() {
            if child.is_text() {
                el.text.push_str(child.text().unwrap_or_default());
            } else if child.is_element() && depth < XML_DEPTH_MAX {
                el.children.push(El::read(child, depth + 1));
            }
        }
        el
    }

    /// About how many bytes it takes.
    fn weight(&self) -> usize {
        let own = 200 + self.ns.len() + self.name.len() + self.text.len() + self.attrs.iter().map(|(n, v)| n.len() + v.len() + 48).sum::<usize>();
        own + self.children.iter().map(El::weight).sum::<usize>()
    }

    /// Whether this is the element `name` of `ns`.
    #[must_use]
    pub fn is(&self, ns: &str, name: &str) -> bool {
        self.ns == ns && self.name == name
    }

    /// The first element `name` of `ns` directly in this one.
    #[must_use]
    pub fn inner(&self, ns: &str, name: &str) -> Option<&El> {
        self.children.iter().find(|c| c.is(ns, name))
    }

    /// Whether `name` of `ns` is anywhere below.
    #[must_use]
    pub fn has(&self, ns: &str, name: &str) -> bool {
        self.children.iter().any(|c| c.is(ns, name) || c.has(ns, name))
    }

    /// The addresses in the `DAV:href` children, trimmed.
    #[must_use]
    pub fn hrefs(&self) -> Vec<String> {
        self.children
            .iter()
            .filter(|c| c.is(DAV, "href"))
            .map(|c| c.text.trim().to_string())
            .filter(|h| !h.is_empty())
            .collect()
    }

    /// The attribute `name`.
    #[must_use]
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

/// What the server says of one address.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Said {
    pub href: String,
    /// The status of the whole (an entry that is gone: 404); `None` when the properties have their own.
    pub status: Option<u16>,
    /// The properties it has (status 200).
    pub props: Vec<El>,
}

impl Said {
    /// The property `name` of `ns`.
    #[must_use]
    pub fn prop(&self, ns: &str, name: &str) -> Option<&El> {
        self.props.iter().find(|p| p.is(ns, name))
    }

    /// The text of the property, trimmed; `None` when it is missing or empty.
    #[must_use]
    pub fn text(&self, ns: &str, name: &str) -> Option<String> {
        self.prop(ns, name).map(|p| p.text.trim().to_string()).filter(|t| !t.is_empty())
    }
}

/// A whole answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Multi {
    pub said: Vec<Said>,
    pub sync_token: Option<String>,
}

/// `HTTP/1.1 404 Not Found`: 404.
fn status_of(text: &str) -> Option<u16> {
    text.split_whitespace().nth(1)?.parse().ok()
}

fn document(body: &[u8]) -> Result<String, String> {
    let body = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
    String::from_utf8(body.to_vec()).map_err(|_| String::from("the answer is not text"))
}

/// Whether an element of `text` has more than [`XML_ATTRS_MAX`] attributes: the reader compares each with all the others.
fn has_too_many_attributes(text: &str) -> bool {
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        rest = &rest[at..];
        let skipped = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")].iter().find(|(begin, _)| rest.starts_with(begin));
        if let Some((begin, end)) = skipped {
            let Some(end_at) = rest[begin.len()..].find(end) else { return false };
            rest = &rest[begin.len() + end_at + end.len()..];
            continue;
        }
        let (mut quote, mut count, mut end) = (None, 0, rest.len());
        for (i, b) in rest.bytes().enumerate() {
            match (quote, b) {
                (Some(q), b) if b == q => quote = None,
                (Some(_), _) => {}
                (None, b'"' | b'\'') => quote = Some(b),
                (None, b'=') => count += 1,
                (None, b'>') => {
                    end = i + 1;
                    break;
                }
                _ => {}
            }
        }
        if count > XML_ATTRS_MAX {
            return true;
        }
        rest = &rest[end..];
    }
    false
}

fn options<'a>() -> ParsingOptions<'a> {
    ParsingOptions { allow_dtd: false, nodes_limit: XML_NODES_MAX, ..ParsingOptions::default() }
}

/// Reads a `multistatus`.
///
/// # Errors
///
/// The answer is no XML, or another document.
pub fn multistatus(body: &[u8]) -> Result<Multi, String> {
    let text = document(body)?;
    if has_too_many_attributes(&text) {
        return Err(String::from("an element of the answer has too many attributes"));
    }
    let doc = Document::parse_with_options(&text, options()).map_err(|e| e.to_string())?;
    let root = El::read(doc.root_element(), 0);
    if !root.is(DAV, "multistatus") {
        return Err(format!("the answer is a {:?}, not a multistatus", root.name));
    }
    let mut out = Multi {
        sync_token: root.inner(DAV, "sync-token").map(|t| t.text.trim().to_string()).filter(|t| !t.is_empty()),
        ..Multi::default()
    };
    for mut response in root.children.into_iter().filter(|c| c.is(DAV, "response")) {
        let hrefs = response.hrefs();
        let status = response.inner(DAV, "status").and_then(|s| status_of(&s.text));
        let mut props = Vec::new();
        for stat in response.children.iter_mut().filter(|c| c.is(DAV, "propstat")) {
            let code = stat.inner(DAV, "status").and_then(|s| status_of(&s.text)).unwrap_or(200);
            if (200..300).contains(&code) {
                for prop in stat.children.iter_mut().filter(|c| c.is(DAV, "prop")) {
                    props.append(&mut prop.children);
                }
            }
        }
        // one answer may speak of several addresses at once (RFC 4918, 14.24); when it says too much of them, each is
        // named only, and asked for on its own
        if hrefs.len() > 1 && props.iter().map(El::weight).sum::<usize>().saturating_mul(hrefs.len()) > SHARED_BYTES_MAX {
            props.clear();
        }
        for (i, href) in hrefs.iter().enumerate() {
            let props = if i + 1 == hrefs.len() { std::mem::take(&mut props) } else { props.clone() };
            out.said.push(Said { href: href.clone(), status, props });
        }
    }
    Ok(out)
}

/// Any document as an element: what the server in memory reads of a request.
#[cfg(any(test, feature = "testing"))]
#[must_use]
pub fn element(body: &[u8]) -> Option<El> {
    let text = document(body).ok()?;
    let doc = Document::parse_with_options(&text, options()).ok()?;
    Some(El::read(doc.root_element(), 0))
}

/// The conditions an error answer names (`DAV:error`): each its element.
#[must_use]
pub fn conditions(body: &[u8]) -> Vec<El> {
    let Ok(text) = document(body) else { return Vec::new() };
    if has_too_many_attributes(&text) {
        return Vec::new();
    }
    match Document::parse_with_options(&text, options()) {
        Ok(doc) => {
            let root = El::read(doc.root_element(), 0);
            if root.is(DAV, "error") {
                root.children
            } else {
                Vec::new()
            }
        }
        Err(_) => Vec::new(),
    }
}

/// `text` inside an element.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // no XML text can hold these
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

/// The start of a request's document: `root` (`d:propfind`) with every namespace a request here uses.
#[must_use]
pub fn request(root: &str, inner: &str) -> Vec<u8> {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<{root} xmlns:d=\"{DAV}\" xmlns:c=\"{CAL}\" xmlns:b=\"{CARD}\" \
         xmlns:cs=\"{CS}\" xmlns:a=\"{APPLE}\">{inner}</{root}>\n"
    )
    .into_bytes()
}

#[cfg(test)]
#[path = "xml_test.rs"]
mod xml_test;
