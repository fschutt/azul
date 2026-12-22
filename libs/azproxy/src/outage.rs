//! What visitors get while the database of a site does not answer: the pages that are kept, or that the app makes from kept answers however old they
//! are ([`crate::answers`]), with a line on top that says so. Everything else is a page of the proxy with status 503, and the app is not asked: a sign-in,
//! a form, an order. So nothing is lost without a word, and nobody sees a site that takes itself for a new one because it finds no settings.
//!
//! Nothing of this is kept, by the proxy or by a browser. When the database is back every page is made again.

use crate::http::{self, Response};

/// The seconds after which a browser may ask again.
const RETRY_S: u64 = 30;

/// A line in the language of the visitor: German for whoever asks for it first, else English.
struct Words {
    banner: &'static str,
    title: &'static str,
    page: &'static str,
    lost: &'static str,
}

static ENGLISH: Words = Words {
    banner: "This site cannot reach its database at the moment. You see an earlier copy of the page. Nothing can be saved, sent or ordered until it is back.",
    title: "Back in a moment",
    page: "This site cannot reach its database at the moment. Please try again in a few minutes.",
    lost: "What you sent was not saved.",
};
static GERMAN: Words = Words {
    banner: "Diese Website erreicht ihre Datenbank gerade nicht. Sie sehen eine frühere Fassung der Seite. Bis die Datenbank wieder da ist, lässt sich nichts speichern, absenden oder bestellen.",
    title: "Gleich wieder da",
    page: "Diese Website erreicht ihre Datenbank gerade nicht. Bitte versuchen Sie es in einigen Minuten noch einmal.",
    lost: "Was Sie abgeschickt haben, wurde nicht gespeichert.",
};

fn words(accept_language: Option<&str>) -> (&'static str, &'static Words) {
    let first = accept_language.unwrap_or("").split([',', ';', '-']).next().unwrap_or("").trim();
    if first.eq_ignore_ascii_case("de") { ("de", &GERMAN) } else { ("en", &ENGLISH) }
}

/// The line. Its look is in attributes: a site whose policy forbids styles shows it as well.
fn banner(text: &str) -> String {
    format!("<table width=\"100%\" cellpadding=\"12\" cellspacing=\"0\" border=\"0\" bgcolor=\"#8a3b00\" role=\"alert\"><tr><td align=\"center\"><font color=\"#ffffff\" face=\"sans-serif\" size=\"3\">{text}</font></td></tr></table>")
}

/// The place behind the tag `<body ...>`.
fn body_at(page: &[u8]) -> Option<usize> {
    let start = page.windows(5).position(|part| part.eq_ignore_ascii_case(b"<body"))?;
    if !matches!(page.get(start + 5), Some(b' ' | b'>' | b'\n' | b'\r' | b'\t' | b'/')) {
        return None;
    }
    let mut quote = None;
    for (at, byte) in page.iter().enumerate().skip(start + 5) {
        match (quote, byte) {
            (None, b'"' | b'\'') => quote = Some(*byte),
            (Some(open), _) if open == *byte => quote = None,
            (None, b'>') => return Some(at + 1),
            _ => {}
        }
    }
    None
}

/// A kept page with the line on top. `None` for a page that has no place for it: then nobody would know that it is an old one. What is no page of
/// HTML (a feed) goes as it is.
#[must_use]
pub fn copy(plain: &[u8], content_type: &str, headers: &[(String, String)], accept_language: Option<&str>, head_only: bool, now: u64) -> Option<Response> {
    let body = if content_type.to_ascii_lowercase().starts_with("text/html") {
        let at = body_at(plain)?;
        [&plain[..at], banner(words(accept_language).1.banner).as_bytes(), &plain[at..]].concat()
    } else {
        plain.to_vec()
    };
    let mut response = http::bytes(200, body, now);
    if let Some((_, value)) = response.headers.iter_mut().find(|(name, _)| *name == "Content-Type") {
        *value = content_type.to_string();
    }
    // The type and the rule for caches are the ones of this answer; everything else is as the page came.
    let own = ["content-type", "content-length", "content-encoding", "cache-control", "etag", "last-modified", "date", "server", "connection", "x-content-type-options"];
    response.extra = headers.iter().filter(|(name, _)| !own.contains(&name.to_ascii_lowercase().as_str())).cloned().collect();
    response.send_body = !head_only;
    Some(response)
}

/// The page for everything that needs the database. `writes`: the visitor sent something.
#[must_use]
pub fn refusal(accept_language: Option<&str>, writes: bool, head_only: bool, now: u64) -> Response {
    let (language, words) = words(accept_language);
    let lost = if writes { format!("<p>{}</p>", words.lost) } else { String::new() };
    let page = format!("<!doctype html><html lang=\"{language}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{0}</title><style>body{{font:1.1rem/1.5 system-ui,sans-serif;max-width:34rem;margin:18vh auto;padding:0 1.5rem}}h1{{font-size:1.5rem}}</style></head><body><h1>{0}</h1><p>{1}</p>{lost}</body></html>", words.title, words.page);
    let mut response = http::html(503, page.into_bytes(), now);
    response.headers.push(("Retry-After", RETRY_S.to_string()));
    response.send_body = !head_only;
    response
}

#[cfg(test)]
#[path = "outage_test.rs"]
mod tests;
