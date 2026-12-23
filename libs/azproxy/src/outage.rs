//! What visitors get while the database of a site does not answer: the pages that are kept, or that the app makes from kept answers however old they
//! are ([`crate::answers`]), with a line on top that says so. Everything else is a page of the proxy with status 503, and the app is not asked: a sign-in,
//! a form, an order. So nothing is lost without a word, and nobody sees a site that takes itself for a new one because it finds no settings.
//!
//! In the first moment nobody knows yet that the database is away, and the app is asked. What it makes of a question without an answer (its own page of
//! an error, or the way to its installation) is held back, and the visitor gets the page of the proxy ([`Outlet`]).
//!
//! Nothing of this is kept, by the proxy or by a browser. When the database is back every page is made again.

use std::io::{self, Read, Write};

use azrun::{bridge::Relayed, http::Request};

use crate::{
    backstage::{backstage_of_address, Backstage},
    http::{self, Response},
    typed::{self, Typed},
};

/// The seconds after which a browser may ask again.
const RETRY_S: u64 = 30;

/// A line in the language of the visitor: German for whoever asks for it first, else English.
struct Words {
    banner: &'static str,
    title: &'static str,
    page: &'static str,
    lost: &'static str,
    unsure: &'static str,
    again: &'static str,
    send: &'static str,
}

/// What became of what a visitor sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sent {
    /// He only looked at a page.
    Nothing,
    /// The app did not get it. It stands on the page when it may.
    NotSaved(Typed),
    /// The app got it, and lost its database somewhere on the way.
    Unsure,
}

impl Sent {
    /// For a request that the app does not get; `body` is what comes behind its head.
    pub fn unasked(request: &Request, is_secure: bool, body: &mut impl Read) -> Sent {
        if crate::kept::changes(&request.method) { Sent::NotSaved(typed::read(request, is_secure, body)) } else { Sent::Nothing }
    }
}

static ENGLISH: Words = Words {
    banner: "This site cannot reach its database at the moment. You see an earlier copy of the page. Nothing can be saved, sent or ordered until it is back.",
    title: "Back in a moment",
    page: "This site cannot reach its database at the moment. Please try again in a few minutes.",
    lost: "What you sent was not saved.",
    unsure: "It is not certain that what you sent was saved. Please check before you send it again.",
    again: "It is still here. Send it again when the site is back.",
    send: "Send again",
};
static GERMAN: Words = Words {
    banner: "Diese Website erreicht ihre Datenbank gerade nicht. Sie sehen eine frühere Fassung der Seite. Bis die Datenbank wieder da ist, lässt sich nichts speichern, absenden oder bestellen.",
    title: "Gleich wieder da",
    page: "Diese Website erreicht ihre Datenbank gerade nicht. Bitte versuchen Sie es in einigen Minuten noch einmal.",
    lost: "Was Sie abgeschickt haben, wurde nicht gespeichert.",
    unsure: "Es ist nicht sicher, ob gespeichert wurde, was Sie abgeschickt haben. Bitte sehen Sie nach, bevor Sie es noch einmal absenden.",
    again: "Es steht noch hier. Schicken Sie es noch einmal ab, sobald die Website wieder da ist.",
    send: "Noch einmal absenden",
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

/// The page for everything that needs the database.
#[must_use]
pub fn refusal(accept_language: Option<&str>, sent: &Sent, head_only: bool, now: u64) -> Response {
    let (language, words) = words(accept_language);
    let lost = match sent {
        Sent::Nothing => String::new(),
        Sent::NotSaved(typed) => format!("<p>{}</p>{}", words.lost, typed::form(typed, words.again, words.send)),
        Sent::Unsure => format!("<p>{}</p>", words.unsure),
    };
    let page = format!("<!doctype html><html lang=\"{language}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{0}</title><style>body{{font:1.1rem/1.5 system-ui,sans-serif;max-width:34rem;margin:18vh auto;padding:0 1.5rem}}h1{{font-size:1.5rem}}textarea,button{{font:inherit;padding:.5rem}}textarea:not([hidden]){{display:block;box-sizing:border-box;width:100%;margin:0 0 1rem}}</style></head><body><h1>{0}</h1><p>{1}</p>{lost}</body></html>", words.title, words.page);
    let mut response = http::html(503, page.into_bytes(), now);
    response.headers.push(("Retry-After", RETRY_S.to_string()));
    response.send_body = !head_only;
    response
}

/// What was done with the answer of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Passage {
    /// Nothing of it came yet.
    NotYet,
    /// It goes to the visitor.
    Open,
    /// It is thrown away: the visitor got the page of the proxy.
    Held,
}

/// The way of an answer of the app to a visitor. A page of an error, or the way to the installation, that comes after a question without an answer goes
/// no further.
pub struct Outlet<'a, M: Fn() -> u64> {
    inner: &'a mut dyn Write,
    request: &'a Request,
    /// The headers that the proxy adds to the answer of the app.
    added: &'a [(String, String)],
    /// How many questions of the app got no answer so far, and how many it were when the request began.
    missed: M,
    before: u64,
    passage: Passage,
}

impl<'a, M: Fn() -> u64> Outlet<'a, M> {
    pub fn new(inner: &'a mut dyn Write, request: &'a Request, added: &'a [(String, String)], missed: M) -> Self {
        let before = missed();
        Outlet { inner, request, added, missed, before, passage: Passage::NotYet }
    }

    /// How the request ended for the visitor.
    #[must_use]
    pub fn end(&self, relayed: Relayed) -> Relayed {
        match self.passage {
            Passage::NotYet | Passage::Open => relayed,
            Passage::Held => Relayed { status: 503, bytes: 0, refused: true, ..relayed },
        }
    }
}

/// Whether the head of an answer is what an app says without its database: a page of an error, as a person sees it. An app whose settings do not come may
/// take itself for a new one and send the visitor to its installer.
fn is_lost(head: &[u8]) -> bool {
    let end = head.windows(4).position(|four| four == b"\r\n\r\n").unwrap_or(head.len());
    let text = String::from_utf8_lossy(&head[..end]);
    let header = |name: &str| text.lines().filter_map(|line| line.split_once(':')).find(|(have, _)| have.eq_ignore_ascii_case(name)).map(|(_, value)| value);
    match text.get(9..12).and_then(|status| status.parse::<u16>().ok()) {
        // An answer for a script has the form that the script knows, and a 503 is the word of a site about itself.
        Some(500) => header("content-type").is_none_or(|kind| kind.trim_start().starts_with("text/html")),
        Some(300..=399) => header("location").is_some_and(leads_to_a_setup),
        Some(_) | None => false,
    }
}

/// Whether an address is the one of an installer.
fn leads_to_a_setup(address: &str) -> bool {
    match backstage_of_address(address) {
        Some(Backstage::Setup) => true,
        Some(Backstage::SignIn | Backstage::Work | Backstage::Programs) | None => false,
    }
}

impl<M: Fn() -> u64> Write for Outlet<'_, M> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        match self.passage {
            Passage::Held => return Ok(buffer.len()),
            Passage::Open => {}
            // The whole head comes in one piece; "go on" is the word before it.
            Passage::NotYet if buffer.is_empty() || buffer.starts_with(b"HTTP/1.1 100 ") => {}
            Passage::NotYet if is_lost(buffer) && (self.missed)() != self.before => {
                self.passage = Passage::Held;
                let sent = if crate::kept::changes(&self.request.method) { Sent::Unsure } else { Sent::Nothing };
                let mut page = refusal(self.request.header("Accept-Language"), &sent, self.request.method == "HEAD", crate::clock::now());
                page.extra.extend(self.added.iter().filter(|(name, _)| name.eq_ignore_ascii_case("Strict-Transport-Security")).cloned());
                http::write_response(&mut *self.inner, &page, None)?;
                return Ok(buffer.len());
            }
            Passage::NotYet => self.passage = Passage::Open,
        }
        self.inner.write_all(buffer)?;
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
#[path = "outage_test.rs"]
mod tests;
