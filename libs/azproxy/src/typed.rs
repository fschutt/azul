//! What a visitor typed into a form while the site cannot take it ([`crate::outage`]): it stands on the page that says so, and one press sends it again.
//!
//! Only what a page of the site itself sent: else another site could have a request sent in the name of a visitor by one press of his. Only one
//! with words in it, never one with a password, a code or the number of a card, none with a file, and none above a cap. Nothing of it is kept on the server.

use std::{
    io::Read,
    time::{Duration, Instant},
};

use azrun::http::{framing, percent_decode, Framing, Request};

use crate::{
    backstage::{backstage_of, Backstage},
    relay::route::{same_origin, Head},
    visitor::page::escaped,
};

/// The most bytes of a form, and the most fields.
const MOST_BYTES: u64 = 64 * 1024;
const MOST_FIELDS: usize = 200;
/// The time that a form has to come in.
const MOST_TIME: Duration = Duration::from_secs(10);
/// Parts of the names of fields that belong on no page: a form with one of them that is filled in is typed again.
static SECRET: [&str; 20] = ["pass", "pwd", "kennwort", "secret", "card", "ccnum", "kredit", "cvc", "cvv", "iban", "account", "otp", "2fa", "mfa", "factor", "authcode", "smscode", "securitycode", "konto", "verif"];
/// The same for whole words, which others hold too (`shipping`, `postcode`).
static SECRET_WORDS: [&str; 5] = ["pin", "tan", "cc", "code", "pw"];

/// What a visitor sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typed {
    /// The address that it goes to, and the fields in their order.
    Form { target: String, fields: Vec<(String, String)> },
    /// It is not shown again: no form, one of another site, one with a secret or a file in it, one without words, or one that did not come whole.
    NotShown,
}

fn header<'a>(request: &'a Request, name: &str) -> &'a str {
    request.headers.iter().find(|(have, _)| have.eq_ignore_ascii_case(name)).map_or("", |(_, value)| value.trim())
}

fn part(text: &str) -> Option<String> {
    percent_decode(&text.replace('+', " "))
}

/// The fields of a form; `None` for a text that is none, for one with a secret in it, and for one without words, which is soon typed again.
fn fields(text: &str) -> Option<Vec<(String, String)>> {
    let fields: Vec<(String, String)> = text.split('&').filter(|pair| !pair.is_empty()).map(|pair| {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        Some((part(name)?, part(value)?))
    }).collect::<Option<_>>()?;
    (!fields.is_empty() && fields.len() <= MOST_FIELDS && !fields.iter().any(|(name, value)| is_secret(name, value)) && fields.iter().any(|(name, value)| is_text(name, value))).then_some(fields)
}

fn is_secret(name: &str, value: &str) -> bool {
    let name = name.to_ascii_lowercase();
    !value.is_empty() && (SECRET.iter().any(|word| name.contains(word)) || name.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| SECRET_WORDS.contains(&word)) || is_card(value))
}

/// Whether a value is the number of a card: 14 to 19 digits, in groups or not, whose last one fits the others. A time in milliseconds has 13.
fn is_card(value: &str) -> bool {
    let digits: Vec<u32> = value.chars().filter(|c| !c.is_whitespace() && *c != '-').map(|c| c.to_digit(10)).collect::<Option<_>>().unwrap_or_default();
    let sum: u32 = digits.iter().rev().enumerate().map(|(at, digit)| if at % 2 == 0 { *digit } else { digit * 2 / 10 + digit * 2 % 10 }).sum();
    (14..=19).contains(&digits.len()) && sum % 10 == 0
}

/// Whether somebody wrote words: they can be read and changed on the page. The text of a button is none.
fn is_text(name: &str, value: &str) -> bool {
    value.trim().contains(char::is_whitespace) && !name.to_ascii_lowercase().contains("submit")
}

/// Whether the form goes to a page where people sign in. One whose address cannot be read may be.
fn is_a_sign_in(target: &str) -> bool {
    let path = percent_decode(target.split('?').next().unwrap_or(""));
    path.is_none_or(|path| match backstage_of(&path) {
        Some(Backstage::SignIn) => true,
        Some(Backstage::Work | Backstage::Programs | Backstage::Setup) | None => false,
    })
}

/// Reads the form of `request` from `body`. What is no form to show again is not read.
pub fn read(request: &Request, is_secure: bool, body: &mut impl Read) -> Typed {
    let kind = header(request, "Content-Type").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let head = Head { method: &request.method, path: "", host: "", secure: is_secure, headers: &request.headers, address: None };
    let length = match framing(&request.headers) {
        Ok(Framing::Fixed(length)) if (1..=MOST_BYTES).contains(&length) => length,
        Ok(Framing::Fixed(_) | Framing::None | Framing::Chunked) | Err(_) => return Typed::NotShown,
    };
    if request.method != "POST" || kind != "application/x-www-form-urlencoded" || !header(request, "Expect").is_empty() || !same_origin(&head) || is_a_sign_in(&request.target) {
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
        // The first line end behind the tag is none of the text.
        out.push_str(&format!("<textarea name=\"{}\" rows=\"6\"{}>\n{}</textarea>", escaped(name), if is_text(name, value) { "" } else { " hidden" }, escaped(value)));
    }
    out.push_str(&format!("<button>{button}</button></form>"));
    out
}

#[cfg(test)]
#[path = "typed_test.rs"]
mod tests;
