//! A `mailto:` link as the system hands it to the app (RFC 6068): the recipients, the subject and
//! the body it asks a compose window to start with. Pure: no azul types.
//!
//! What a link is not allowed to do. It never attaches a file: `attach=`, the classic way to make a
//! mail client send a local file, is ignored with every other header field the compose window does
//! not show (only `to`, `cc`, `bcc`, `subject` and `body` are read). A line break or any other control
//! character in an address or in the subject is removed (header injection). The caps keep a link from
//! making a window of a size nobody asked for: [`MAX_LINK_BYTES`], [`MAX_ADDRESSES`] a field,
//! [`MAX_SUBJECT_CHARS`], [`MAX_BODY_BYTES`]; what was cut is told in [`Mailto::cut`].

/// The longest link read: a longer one is not a link a person clicked.
pub(crate) const MAX_LINK_BYTES: usize = 256 * 1024;

/// The most addresses one of To, Cc and Bcc takes from a link.
pub(crate) const MAX_ADDRESSES: usize = 16;

/// The most characters of a subject (RFC 5322 allows a header line 998).
pub(crate) const MAX_SUBJECT_CHARS: usize = 256;

/// The most bytes of a body a link starts a message with.
pub(crate) const MAX_BODY_BYTES: usize = 64 * 1024;

/// What a link asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Mailto {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: String,
    /// Plain text, lines separated by `\n`.
    pub body: String,
    /// What was cut to fit the caps, in the order it was found.
    pub cut: Vec<Cut>,
}

/// A part of a link that did not fit its cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cut {
    /// More than [`MAX_ADDRESSES`] addresses in a field.
    Addresses,
    /// More than [`MAX_SUBJECT_CHARS`] characters.
    Subject,
    /// More than [`MAX_BODY_BYTES`] bytes.
    Body,
}

/// The `mailto:` link `link` as what it asks for; `None` where it is no such link or is longer than
/// [`MAX_LINK_BYTES`]. A bare `mailto:` is a link too: an empty message.
#[must_use]
pub(crate) fn parse(link: &str) -> Option<Mailto> {
    if link.len() > MAX_LINK_BYTES {
        return None;
    }
    let link = link.trim();
    let scheme = link.get(.."mailto:".len())?;
    if !scheme.eq_ignore_ascii_case("mailto:") {
        return None;
    }
    let rest = &link["mailto:".len()..];
    // `mailto://person@example.org` is written by some programs
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    // a fragment is the page's, not the message's
    let rest = rest.split('#').next().unwrap_or("");
    let (recipients, query) = match rest.split_once('?') {
        Some((recipients, query)) => (recipients, query),
        None => (rest, ""),
    };

    let mut mailto = Mailto::default();
    let mut cut = Cuts::default();
    add_addresses(&mut mailto.to, recipients, &mut cut);
    let (mut subject, mut body) = (None, None);
    for field in query.split('&') {
        let Some((name, value)) = field.split_once('=') else {
            continue;
        };
        match decode(name).trim().to_ascii_lowercase().as_str() {
            "to" => add_addresses(&mut mailto.to, value, &mut cut),
            "cc" => add_addresses(&mut mailto.cc, value, &mut cut),
            "bcc" => add_addresses(&mut mailto.bcc, value, &mut cut),
            // the first of a field that may stand once wins
            "subject" if subject.is_none() => subject = Some(decode(value)),
            "body" if body.is_none() => body = Some(decode(value)),
            // `attach`, `in-reply-to`, whatever else: not the link's to set
            _ => {}
        }
    }
    if let Some(subject) = subject {
        let (subject, was_cut) = subject_of(&subject);
        mailto.subject = subject;
        cut.subject = was_cut;
    }
    if let Some(body) = body {
        let (body, was_cut) = body_of(&body);
        mailto.body = body;
        cut.body = was_cut;
    }
    mailto.cut = cut.in_order();
    Some(mailto)
}

/// The caps a link ran into, before they are put in the order of [`Cut`].
#[derive(Default)]
struct Cuts {
    addresses: bool,
    subject: bool,
    body: bool,
}

impl Cuts {
    fn in_order(&self) -> Vec<Cut> {
        let mut out = Vec::new();
        if self.addresses {
            out.push(Cut::Addresses);
        }
        if self.subject {
            out.push(Cut::Subject);
        }
        if self.body {
            out.push(Cut::Body);
        }
        out
    }
}

/// The addresses of one `to` part, split at the commas that stand there as written (a comma that
/// is percent-encoded belongs to its address), decoded, without control characters.
fn add_addresses(into: &mut Vec<String>, part: &str, cut: &mut Cuts) {
    for raw in part.split(',') {
        let address = header_text(&decode(raw));
        if address.is_empty() {
            continue;
        }
        // a field takes no more than the cap: the rest is cut, and said
        if into.len() >= MAX_ADDRESSES {
            cut.addresses = true;
            continue;
        }
        into.push(address);
    }
}

/// `text` as one line of a header: no control character (a line break would start another header),
/// trimmed.
fn header_text(text: &str) -> String {
    let line: String = text.chars().filter(|c| !c.is_control()).collect();
    line.trim().to_string()
}

/// The subject: one line, at most [`MAX_SUBJECT_CHARS`] characters; whether it was cut.
fn subject_of(text: &str) -> (String, bool) {
    let line = header_text(text);
    if line.chars().count() > MAX_SUBJECT_CHARS {
        (line.chars().take(MAX_SUBJECT_CHARS).collect(), true)
    } else {
        (line, false)
    }
}

/// The body: lines separated by `\n`, no control character but the tab, at most [`MAX_BODY_BYTES`]
/// bytes (cut at a character); whether it was cut.
fn body_of(text: &str) -> (String, bool) {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut body: String = normalized
        .chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect();
    if body.len() <= MAX_BODY_BYTES {
        return (body, false);
    }
    let mut end = MAX_BODY_BYTES;
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    body.truncate(end);
    (body, true)
}

/// `text` with its `%HH` escapes decoded as UTF-8 (a byte that is no UTF-8 becomes U+FFFD); a `%`
/// that no two hex digits follow stays as it is, and `+` is a plus (RFC 6068 has no `+` for a
/// space).
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let high = bytes.get(i + 1).copied().and_then(hex);
            let low = bytes.get(i + 2).copied().and_then(hex);
            if let (Some(high), Some(low)) = (high, low) {
                out.push(high * 16 + low);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The value of one hex digit.
const fn hex(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
#[path = "mailto_test.rs"]
mod mailto_test;
