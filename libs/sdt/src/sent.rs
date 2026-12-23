//! What a visitor gets of a site: its files as they are in the folder and as they go out, compressed and with the smallest form of each
//! picture, and the same for the first page with what it names.

use std::collections::{HashMap, HashSet};

/// The most files of a page that are counted.
const PAGE_FILES: usize = 2000;

/// Bytes before and after the packager.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bytes {
    pub before: u64,
    pub after: u64,
}

impl Bytes {
    fn add(&mut self, other: Bytes) {
        self.before += other.before;
        self.after += other.after;
    }
}

/// What a visitor gets, in all and with the first page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    pub all: Bytes,
    /// `/index.html` with the styles, the scripts, the icons and the pictures that its tags name; `None` for a site without that file.
    pub page: Option<Bytes>,
}

/// Adds up `files` (each path once); `page` is the text of `/index.html`.
#[must_use]
pub fn count(files: &HashMap<&str, Bytes>, page: Option<&[u8]>) -> Sent {
    let mut sent = Sent::default();
    for (_, &bytes) in files.iter().filter(|(path, _)| !path.to_ascii_lowercase().ends_with(".php")) {
        sent.all.add(bytes);
    }
    if let (Some(text), Some(&own)) = (page, files.get("/index.html")) {
        let mut all = own;
        for path in named(&String::from_utf8_lossy(text)) {
            if let Some(&bytes) = files.get(path.as_str()).filter(|_| path != "/index.html") {
                all.add(bytes);
            }
        }
        sent.page = Some(all);
    }
    sent
}

/// The files that a browser loads with a page at the top of the site, each once. A picture that waits until it is scrolled to is not among them.
fn named(html: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        rest = &rest[at..];
        if rest.starts_with("<!--") {
            rest = rest.find("-->").map_or("", |end| &rest[end..]);
            continue;
        }
        let Some((name, attributes, end)) = tag(rest) else {
            rest = &rest[1..];
            continue;
        };
        rest = &rest[end..];
        let value = |wanted: &str| attributes.iter().find(|(key, _)| key == wanted).map_or("", |(_, value)| value.as_str());
        let address = match name.as_str() {
            "script" => {
                rest = rest.as_bytes().windows(8).position(|part| part.eq_ignore_ascii_case(b"</script")).map_or("", |end| &rest[end..]);
                value("src")
            }
            "img" if !value("loading").eq_ignore_ascii_case("lazy") => value("src"),
            "link" if ["stylesheet", "icon", "preload", "modulepreload"].iter().any(|rel| value("rel").split_ascii_whitespace().any(|word| word.eq_ignore_ascii_case(rel))) => value("href"),
            _ => continue,
        };
        if let Some(path) = path_of(address) {
            if out.len() < PAGE_FILES {
                out.insert(path);
            }
        }
    }
    out
}

/// The name of the tag at the start of `text`, its attributes and where it ends.
fn tag(text: &str) -> Option<(String, Vec<(String, String)>, usize)> {
    let inside = &text[1..];
    let name_end = inside.find(|letter: char| !letter.is_ascii_alphanumeric()).filter(|&end| end > 0)?;
    let mut attributes = Vec::new();
    let mut at = name_end;
    loop {
        let rest = &inside[at..];
        let start = at + rest.find(|letter: char| !letter.is_ascii_whitespace() && letter != '/')?;
        if inside[start..].starts_with('>') {
            return Some((inside[..name_end].to_ascii_lowercase(), attributes, start + 2));
        }
        // An attribute has one letter at least, whatever that is.
        let first = inside[start..].chars().next()?.len_utf8();
        let key_end = start + first + inside[start + first..].find(|letter: char| letter.is_ascii_whitespace() || matches!(letter, '=' | '>' | '/'))?;
        let after = inside[key_end..].trim_start();
        let mut value = String::new();
        at = key_end;
        if let Some(given) = after.strip_prefix('=') {
            let given = given.trim_start();
            let from = inside.len() - given.len();
            let (text, end) = match given.chars().next()? {
                quote @ ('"' | '\'') => {
                    let len = given[1..].find(quote)?;
                    (&given[1..=len], from + len + 2)
                }
                _ => {
                    let len = given.find(|letter: char| letter.is_ascii_whitespace() || letter == '>')?;
                    (&given[..len], from + len)
                }
            };
            value = text.replace("&amp;", "&");
            at = end;
        }
        attributes.push((inside[start..key_end].to_ascii_lowercase(), value));
    }
}

/// The path of an address in a page at the top of the site; `None` for one of another site.
fn path_of(address: &str) -> Option<String> {
    let address = address.trim().split(['?', '#']).next().unwrap_or("");
    if address.is_empty() || address.starts_with("//") || address.split('/').next().is_some_and(|first| first.contains(':')) {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in address.split('/') {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            part => parts.push(part),
        }
    }
    let path = format!("/{}", parts.join("/"));
    // `%20` is a space.
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let coded = path.get(at + 1..at + 3).filter(|_| bytes[at] == b'%').and_then(|two| u8::from_str_radix(two, 16).ok());
        out.push(coded.unwrap_or(bytes[at]));
        at += if coded.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
#[path = "sent_test.rs"]
mod tests;
