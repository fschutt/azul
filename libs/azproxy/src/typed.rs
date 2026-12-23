//! What a visitor typed into a form while the site cannot take it ([`crate::outage`]): it stands on the page that says so, and one press sends it again.
//!
//! Only what a page of the site itself sent: else another site could have a request sent in the name of a visitor by one press of his. Never a form with a
//! password, a code or a card in it, none with a file, and none above a cap. Nothing of it is kept on the server.

use std::{
    io::Read,
    time::{Duration, Instant},
};

use azrun::http::{framing, percent_decode, Framing, Request};

use crate::{
    relay::route::{same_origin, Head},
    visitor::page::escaped,
};

/// The most bytes of a form, and the most fields.
const MOST_BYTES: u64 = 64 * 1024;
const MOST_FIELDS: usize = 200;
/// The time that a form has to come in.
const MOST_TIME: Duration = Duration::from_secs(10);
/// Parts of the names of fields that nobody reads on a page: a form with one of them that is filled in is typed again.
static SECRET: [&str; 10] = ["pass", "pwd", "secret", "card", "cvc", "cvv", "iban", "account", "otp", "2fa"];

/// What a visitor sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typed {
    /// The address that it goes to, and the fields in their order.
    Form { target: String, fields: Vec<(String, String)> },
    /// It is not shown again: no form, one of another site, one with a secret or a file in it, or one that did not come whole.
    NotShown,
}

fn header<'a>(request: &'a Request, name: &str) -> &'a str {
    request.headers.iter().find(|(have, _)| have.eq_ignore_ascii_case(name)).map_or("", |(_, value)| value.trim())
}

fn part(text: &str) -> Option<String> {
    percent_decode(&text.replace('+', " "))
}

/// The fields of a form; `None` for a text that is none, and for one with a secret in it.
fn fields(text: &str) -> Option<Vec<(String, String)>> {
    let fields: Vec<(String, String)> = text.split('&').filter(|pair| !pair.is_empty()).map(|pair| {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        Some((part(name)?, part(value)?))
    }).collect::<Option<_>>()?;
    let is_secret = |(name, value): &(String, String)| !value.is_empty() && SECRET.iter().any(|word| name.to_ascii_lowercase().contains(word));
    (!fields.is_empty() && fields.len() <= MOST_FIELDS && !fields.iter().any(is_secret)).then_some(fields)
}

/// Reads the form of `request` from `body`. What is no form to show again is not read.
pub fn read(request: &Request, is_secure: bool, body: &mut impl Read) -> Typed {
    let kind = header(request, "Content-Type").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let head = Head { method: &request.method, path: "", host: "", secure: is_secure, headers: &request.headers, address: None };
    let length = match framing(&request.headers) {
        Ok(Framing::Fixed(length)) if (1..=MOST_BYTES).contains(&length) => length,
        Ok(Framing::Fixed(_) | Framing::None | Framing::Chunked) | Err(_) => return Typed::NotShown,
    };
    if request.method != "POST" || kind != "application/x-www-form-urlencoded" || !header(request, "Expect").is_empty() || !same_origin(&head) {
        return Typed::NotShown;
    }
    let until = Instant::now() + MOST_TIME;
    let (mut bytes, mut part) = (Vec::new(), [0; 8 * 1024]);
    let mut body = body.take(length);
    loop {
        match body.read(&mut part) {
            Ok(0) => break,
            Ok(count) if Instant::now() < until => bytes.extend_from_slice(&part[..count]),
            Ok(_) | Err(_) => return Typed::NotShown,
        }
    }
    match String::from_utf8(bytes).ok().filter(|text| text.len() as u64 == length).and_then(|text| fields(&text)) {
        Some(fields) => Typed::Form { target: request.target.clone(), fields },
        None => Typed::NotShown,
    }
}

/// The form for the page: what has words in it can be read and changed. `again` is the sentence above it, `button` the text of its button.
#[must_use]
pub fn form(typed: &Typed, again: &str, button: &str) -> String {
    let (target, fields) = match typed {
        Typed::Form { target, fields } => (target, fields),
        Typed::NotShown => return String::new(),
    };
    let mut out = format!("<p>{again}</p><form method=\"post\" action=\"{}\">", escaped(target));
    for (name, value) in fields {
        let is_text = value.trim().contains(char::is_whitespace);
        // The first line end behind the tag is none of the text.
        out.push_str(&format!("<textarea name=\"{}\" rows=\"6\"{}>\n{}</textarea>", escaped(name), if is_text { "" } else { " hidden" }, escaped(value)));
    }
    out.push_str(&format!("<button>{button}</button></form>"));
    out
}

#[cfg(test)]
#[path = "typed_test.rs"]
mod tests;
