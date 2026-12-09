//! The `Link` header of a paged answer (RFC 8288), as GitHub and GitLab send it:
//! `<https://api.github.com/x?page=2>; rel="next", <https://api.github.com/x?page=9>; rel="last"`.

use crate::limits::MAX_URL_LEN;

/// The links of one answer. A URL longer than [`MAX_URL_LEN`] is dropped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Links {
    pub next: Option<String>,
    pub prev: Option<String>,
    pub first: Option<String>,
    pub last: Option<String>,
}

/// The links a `Link` header holds. Anything that is not a link is skipped, never an error.
#[must_use]
pub fn parse(header: &str) -> Links {
    let mut links = Links::default();
    let mut rest = header;
    while let Some((_, after_open)) = rest.split_once('<') {
        let Some((url, tail)) = after_open.split_once('>') else {
            break;
        };
        // The parameters run to the next link (the next `<`, which stays at the start of `rest`).
        let (params, next_rest) = match tail.find('<') {
            Some(i) => (
                tail.get(..i).unwrap_or_default(),
                tail.get(i..).unwrap_or_default(),
            ),
            None => (tail, ""),
        };
        if url.len() <= MAX_URL_LEN {
            for rel in rels(params) {
                let slot = match rel.as_str() {
                    "next" => &mut links.next,
                    "prev" | "previous" => &mut links.prev,
                    "first" => &mut links.first,
                    "last" => &mut links.last,
                    _ => continue,
                };
                if slot.is_none() {
                    *slot = Some(url.to_string());
                }
            }
        }
        rest = next_rest;
    }
    links
}

/// The values of every `rel=` parameter (`rel="next last"` has two).
fn rels(params: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in params.split(';') {
        // The last parameter of a link is followed by the comma that separates it from the next.
        let part = part.trim().trim_end_matches(',').trim();
        if let Some(value) = part.strip_prefix("rel=") {
            for rel in value.trim_matches('"').split_whitespace() {
                out.push(rel.to_ascii_lowercase());
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "link_test.rs"]
mod link_test;
