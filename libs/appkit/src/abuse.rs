//! A report of abuse from AzChat and AzMeet: an email in the person's own mail program, addressed and filled in. The person reads what it
//! says and sends it; no program of ours sends anything.

/// Where reports of abuse go.
pub const ADDRESS: &str = "abuse@azlin.io";

/// The key of the words after the email was opened, with the argument `address`. A desktop does not say whether a mail program took it, so
/// the person is told where the report is and that it is sent from there.
pub const OPENED_KEY: &str = "kit-abuse-opened";

/// The key of the words for a computer on which no mail program opened; it takes the argument `address`.
pub const NO_MAIL_KEY: &str = "kit-abuse-no-mail";

/// The most bytes of a link: Windows opens none that is longer than about 2,000.
const MAX_LINK: usize = 1_900;

/// What is reported.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The program: `AzChat`.
    pub app: &'static str,
    /// Why, in the words the person chose; empty where nobody asked.
    pub reason: String,
    /// The room, by the id its service knows.
    pub room: String,
    /// The person, by the key or the safety code of the device.
    pub person: String,
    /// The name the person goes by.
    pub name: String,
    /// The id of the message, where it is about one.
    pub message: String,
    /// The text of the message. It is cut when the link would be too long.
    pub text: String,
    /// When it was written, in milliseconds since 1970; 0 for no time.
    pub written_ms: u64,
}

/// A character that shows text in another order or on another line than it stands: in a name it could fake a field of the email.
fn misleads(c: char) -> bool {
    matches!(c, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// Everything but the letters a link may hold as they are.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A field on one line, so that a name with line breaks adds no lines of its own to the email.
fn one_line(text: &str) -> String {
    let flat: String = text.chars().map(|c| if c.is_control() || misleads(c) { ' ' } else { c }).take(120).collect();
    flat.trim().to_string()
}

/// The `mailto:` link of the email.
#[must_use]
pub fn link(report: &Report) -> String {
    let mut lines = Vec::new();
    let mut field = |name: &str, value: &str| {
        let value = one_line(value);
        if !value.is_empty() {
            lines.push(format!("{name}: {value}"));
        }
    };
    field("Reason", &report.reason);
    field("Room", &report.room);
    field("Person", &report.person);
    field("Name", &report.name);
    field("Message", &report.message);
    if report.written_ms > 0 {
        field("Written (Unix ms)", &report.written_ms.to_string());
    }
    let mut out = format!("mailto:{ADDRESS}?subject={}&body={}", encode(&format!("{}: report", report.app)), encode(&lines.join("\r\n")));
    let (cut, none) = (encode(" [...]"), encode("\r\n\r\n[no text]"));
    if !report.text.trim().is_empty() {
        out.push_str(&encode("\r\n\r\n"));
        for c in report.text.chars().filter(|c| !misleads(*c)) {
            let next = encode(c.encode_utf8(&mut [0; 4]));
            if out.len() + next.len() + cut.len() > MAX_LINK {
                out.push_str(&cut);
                break;
            }
            out.push_str(&next);
        }
    } else if !report.message.is_empty() {
        out.push_str(&none);
    }
    out
}

/// Opens the email in the person's mail program; `false` where none opened.
#[cfg(feature = "azul")]
#[must_use]
pub fn open(report: &Report) -> bool {
    azul::url::Url::parse(link(report).as_str()).into_result().is_ok_and(|url| url.open())
}

#[cfg(test)]
#[path = "abuse_test.rs"]
mod abuse_test;
