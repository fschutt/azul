//! The mail the sample account shows first: a believable inbox for the pictures of the app.
//!
//! Every name, address, company and number here is made up. The addresses are in domains the
//! standards keep for examples (`example.org`, `example.com`, `example.net`). Nothing is a real
//! person or a real mailbox.
//!
//! The dates are relative. A message is dated at a clock time of a day counted back from today, in
//! the local time zone, so the list always starts with its "Today" and "Yesterday" groups. A clock
//! time later than now is no problem: the list puts a message of today in "Today" at any hour.
//! Some messages are read, two are flagged, three have an attachment and two quote the message they
//! answer.

use chrono::{Duration, NaiveDate, TimeZone};

use crate::sample_de::{self, German};

/// One message of the showcase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mail {
    /// The message as the server would send it.
    pub bytes: Vec<u8>,
    /// The IMAP flags it is filed with: `\Seen` for a read message, `\Flagged` for a flagged one.
    pub flags: Vec<String>,
}

/// An attachment: its file name and its MIME type. The content is a few lines of text.
type Attachment = (&'static str, &'static str);

/// What a message says; the dates come from [`mails`].
struct Spec {
    /// Whole days before today.
    days_ago: i64,
    /// The hour and the minute of the day it is dated at.
    clock: (u32, u32),
    from: &'static str,
    subject: &'static str,
    /// The text, lines separated by `\n`.
    body: &'static str,
    attachment: Option<Attachment>,
    read: bool,
    flagged: bool,
}

/// The address the mail is sent to: the sample account's.
const TO: &str = "Ada Lovelace <ada@example.org>";

/// The inbox, the newest message first.
static INBOX: [Spec; 12] = [
    Spec {
        days_ago: 0,
        clock: (8, 42),
        from: "Mira Solberg <mira@example.org>",
        subject: "Offer for Q4",
        body: "Hi Ada,\n\nthanks for yesterday's call. Here is the offer for the fourth quarter: \
               twelve posters, two proofs and delivery to the studio by 10 December.\n\n\
               If the schedule works for you, I can book the press slot today.\n\nBest,\nMira",
        attachment: None,
        read: false,
        flagged: true,
    },
    Spec {
        days_ago: 0,
        clock: (7, 15),
        from: "Orchard Credit Union <service@orchard-cu.example.com>",
        subject: "Your statement for November is ready",
        body: "Hello Ada,\n\nyour statement for November is ready to read in the app.\n\n\
               For your safety we never send the statement itself by e-mail.\n\nOrchard Credit Union",
        attachment: None,
        read: false,
        flagged: false,
    },
    Spec {
        days_ago: 0,
        clock: (6, 58),
        from: "Kestrel Cloud <billing@kestrel.example.net>",
        subject: "Invoice 2026-11",
        body: "Hello,\n\nthe invoice for November is attached. The amount is taken from your \
               account on 15 December.\n\nKestrel Cloud, Billing",
        attachment: Some(("invoice-2026-11.pdf", "application/pdf")),
        read: false,
        flagged: false,
    },
    Spec {
        days_ago: 1,
        clock: (18, 20),
        from: "Noor Haddad <noor@example.org>",
        subject: "Re: Spring catalogue: proof and paper",
        body: "Both look good to me. I would go for the matt paper, the colours sit better on it.\n\n\
               > Tobias sent the proof this afternoon.\n> > Which paper do you want, matt or gloss?\n\n\
               Noor",
        attachment: None,
        read: true,
        flagged: false,
    },
    Spec {
        days_ago: 1,
        clock: (16, 2),
        from: "Tobias Wren <tobias@studio.example.org>",
        subject: "Re: Spring catalogue: proof and paper",
        body: "Hi both,\n\nthe proof is attached. Which paper do you want, matt or gloss? The printer \
               needs an answer by Friday.\n\n> Can you send the proof as soon as it is done?\n\nTobias",
        attachment: Some(("catalogue-proof.pdf", "application/pdf")),
        read: true,
        flagged: true,
    },
    Spec {
        days_ago: 1,
        clock: (9, 10),
        from: "Lena Vogt <lena@example.org>",
        subject: "Lunch on Thursday?",
        body: "Hi Ada,\n\nare you free on Thursday at noon? The new place by the river has a table.\n\nLena",
        attachment: None,
        read: false,
        flagged: false,
    },
    Spec {
        days_ago: 2,
        clock: (19, 45),
        from: "Harbor & Pine Cafe <hello@harborpine.example.com>",
        subject: "One coffee away from a free one",
        body: "Hello Ada,\n\nyour loyalty card has nine stamps. One more coffee and the next one is on us.\n\n\
               See you soon,\nHarbor & Pine Cafe",
        attachment: None,
        read: false,
        flagged: false,
    },
    Spec {
        days_ago: 3,
        clock: (12, 30),
        from: "Oskar Pell <oskar@example.org>",
        subject: "Photos from the lake",
        body: "Hi Ada,\n\nhere are the photos from Saturday. The one with the heron is my favourite.\n\nOskar",
        attachment: Some(("lake-photos.txt", "text/plain")),
        read: true,
        flagged: false,
    },
    Spec {
        days_ago: 4,
        clock: (10, 5),
        from: "Iris Takahashi <iris@example.org>",
        subject: "Planning meeting moved to 14:00",
        body: "Hi all,\n\nthe planning meeting moves to 14:00 in the small room. Same agenda.\n\nIris",
        attachment: None,
        read: false,
        flagged: false,
    },
    Spec {
        days_ago: 6,
        clock: (15, 12),
        from: "Support Desk <support@kestrel.example.net>",
        subject: "Re: Ticket 4471: print job stuck",
        body: "Hello Ada,\n\nthe job is released and printing again. Please tell us if it stops once more.\n\n\
               Kestrel Support",
        attachment: None,
        read: true,
        flagged: false,
    },
    Spec {
        days_ago: 9,
        clock: (11, 0),
        from: "Felder Bakery <orders@felder-bakery.example.com>",
        subject: "Your order of 24 rolls for Friday",
        body: "Hello Ada,\n\nyour order of 24 rolls is confirmed for Friday morning. You can pick it up \
               from 7:30.\n\nFelder Bakery",
        attachment: None,
        read: true,
        flagged: false,
    },
    Spec {
        days_ago: 12,
        clock: (17, 40),
        from: "Studio Newsletter <news@studio.example.org>",
        subject: "What we printed in November",
        body: "Hello,\n\nthis month: a seven-colour poster, a book of maps and a very long banner.\n\n\
               The studio",
        attachment: None,
        read: true,
        flagged: false,
    },
];

/// The inbox of the showcase in `language`, as of `today` in the zone `tz`, the newest message first.
#[must_use]
pub(crate) fn mails<Tz: TimeZone>(today: NaiveDate, tz: &Tz, language: &str) -> Vec<Mail> {
    let german = azul_appkit::sample::is_german(language);
    INBOX
        .iter()
        .zip(&sample_de::INBOX)
        .enumerate()
        .map(|(n, (spec, words))| render(n + 1, spec, german.then_some(words), today, tz))
        .collect()
}

/// `text` as a header takes it: ASCII as it is, anything else as an encoded word (RFC 2047).
fn header_text(text: &str) -> String {
    use base64::Engine;

    if text.is_ascii() {
        return text.to_string();
    }
    format!("=?utf-8?B?{}?=", base64::engine::general_purpose::STANDARD.encode(text))
}

/// One message as RFC 5322 text.
fn render<Tz: TimeZone>(n: usize, spec: &Spec, german: Option<&German>, today: NaiveDate, tz: &Tz) -> Mail {
    let day = today - Duration::days(spec.days_ago);
    let (hour, minute) = spec.clock;
    let date = day
        .and_hms_opt(hour, minute, 0)
        .and_then(|naive| tz.from_local_datetime(&naive).earliest())
        .map(|local| local.to_rfc2822())
        .unwrap_or_default();
    let (from, subject, body) = match german {
        Some(words) => {
            let address = spec.from.find('<').map_or("", |at| &spec.from[at..]);
            (format!("{} {address}", header_text(words.from)), header_text(words.subject), words.body)
        }
        None => (spec.from.to_string(), spec.subject.to_string(), spec.body),
    };
    let mut head = format!(
        "Message-ID: <showcase-{n:02}@example.org>\r\nDate: {date}\r\nFrom: {from}\r\nTo: {TO}\r\nSubject: {subject}\r\n\
         MIME-Version: 1.0\r\n"
    );
    let text = body.replace('\n', "\r\n");
    let bytes = match spec.attachment {
        None => format!(
            "{head}Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{text}\r\n"
        ),
        Some((name, mime)) => {
            let name = german.map(|words| words.attachment).filter(|name| !name.is_empty()).unwrap_or(name);
            let boundary = format!("showcase-{n:02}");
            head.push_str(&format!("Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n"));
            let content = base64_lines(attachment_text(name).as_bytes());
            format!(
                "{head}--{boundary}\r\nContent-Type: text/plain; charset=utf-8\r\n\
                 Content-Transfer-Encoding: 8bit\r\n\r\n{text}\r\n--{boundary}\r\n\
                 Content-Type: {mime}; name=\"{name}\"\r\nContent-Disposition: attachment; filename=\"{name}\"\r\n\
                 Content-Transfer-Encoding: base64\r\n\r\n{content}\r\n--{boundary}--\r\n"
            )
        }
    };
    let mut flags = Vec::new();
    if spec.read {
        flags.push(String::from("\\Seen"));
    }
    if spec.flagged {
        flags.push(String::from("\\Flagged"));
    }
    Mail {
        bytes: bytes.into_bytes(),
        flags,
    }
}

/// What an attachment holds: a line that says it is a sample.
fn attachment_text(name: &str) -> String {
    format!("{name}: a file of the sample mailbox. It holds nothing.\n")
}

/// `data` as base64 in lines of 76 characters.
fn base64_lines(data: &[u8]) -> String {
    use base64::Engine;

    let encoded = base64::engine::general_purpose::STANDARD.encode(data);
    encoded
        .as_bytes()
        .chunks(76)
        .map(|line| String::from_utf8_lossy(line).into_owned())
        .collect::<Vec<_>>()
        .join("\r\n")
}

#[cfg(test)]
#[path = "sample_showcase_test.rs"]
mod sample_showcase_test;
