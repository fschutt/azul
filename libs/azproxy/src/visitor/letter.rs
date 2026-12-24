//! A mail as it goes over the network. Every header is written here, and no words of a person are ever one or the end of the mail: the subject
//! goes out coded, the text as base64.

use azlin_sdt::text::base64_std;

/// A mail with receivers that are allowed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Letter {
    pub to: Vec<String>,
    pub subject: String,
    pub text: Option<String>,
    pub html: Option<String>,
    pub reply_to: Option<String>,
}

/// An address that can stand in an envelope and in a header: the plain form `name@host.example`, in ASCII.
#[must_use]
pub fn is_address(text: &str) -> bool {
    let Some((name, host)) = text.split_once('@') else { return false };
    let name_good = (1..=64).contains(&name.len()) && !name.starts_with('.') && !name.ends_with('.') && !name.contains("..") && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"!#$&'*+-/=?^_`{|}~.".contains(&byte));
    let label = |label: &str| (1..=63).contains(&label.len()) && !label.starts_with('-') && !label.ends_with('-') && label.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    name_good && host.len() <= 253 && host.contains('.') && host.split('.').all(label) && host.rsplit('.').next().is_some_and(|last| last.bytes().any(|byte| byte.is_ascii_alphabetic()))
}

/// A text in lines of 76 characters of base64: every byte arrives, and no line begins with a point.
fn coded(text: &str) -> String {
    // Mail has CRLF at the end of its lines.
    let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n");
    base64_std(text.as_bytes()).as_bytes().chunks(76).filter_map(|line| std::str::from_utf8(line).ok()).collect::<Vec<_>>().join("\r\n")
}

/// A text as a header value: coded words of at most 75 characters, one on a line, cut between letters.
pub(crate) fn coded_words(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let (mut words, mut now) = (Vec::new(), String::new());
    for letter in text.chars().map(|letter| if letter.is_control() { ' ' } else { letter }) {
        if now.len() + letter.len_utf8() > 45 {
            words.push(std::mem::take(&mut now));
        }
        now.push(letter);
    }
    words.push(now);
    words.iter().map(|word| format!("=?utf-8?B?{}?=", base64_std(word.as_bytes()))).collect::<Vec<_>>().join("\r\n ")
}

/// The whole mail for one receiver. `id` is a random word: the mark between the parts is made of it, too.
#[must_use]
pub fn write(letter: &Letter, to: &str, from: &str, site: &str, id: &str, now: u64) -> String {
    let date = crate::http::http_date(now).replace("GMT", "+0000");
    let mut out = format!("Date: {date}\r\nFrom: <{from}>\r\nTo: <{to}>\r\n");
    if let Some(address) = &letter.reply_to {
        out.push_str(&format!("Reply-To: <{address}>\r\n"));
    }
    out.push_str(&format!("Subject: {}\r\nMessage-ID: <{id}@{site}>\r\nAuto-Submitted: auto-generated\r\nMIME-Version: 1.0\r\n", coded_words(&letter.subject)));
    let part = |kind: &str, text: &str| format!("Content-Type: text/{kind}; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n", coded(text));
    match (&letter.text, &letter.html) {
        (Some(text), Some(html)) => {
            // The parts are base64, which has no "-", so the mark is never in them.
            out.push_str(&format!("Content-Type: multipart/alternative; boundary=\"=-{id}\"\r\n\r\n--=-{id}\r\n{}--=-{id}\r\n{}--=-{id}--\r\n", part("plain", text), part("html", html)));
        }
        (None, Some(html)) => out.push_str(&part("html", html)),
        (text, None) => out.push_str(&part("plain", text.as_deref().unwrap_or(""))),
    }
    out
}
