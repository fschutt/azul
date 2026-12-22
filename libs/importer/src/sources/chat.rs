//! A chat's messages as pages: one page a month, a heading a day. The files of the chat stay files (AzDrive); the page names them.

use chrono::{Datelike, NaiveDateTime};

use super::Reader;
use crate::{
    clean::{self, notebook_name},
    html::escape,
    limits::CHAT_PAGE_BYTES,
    model::{NoteItem, Service},
};

/// One message, its text as Markdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub at: NaiveDateTime,
    /// Who wrote it; empty for a notice of the service ("X joined").
    pub from: String,
    pub text: String,
}

/// Plain text of a message as Markdown: a paragraph a line.
#[must_use]
pub fn body(text: &str) -> String {
    crate::html::paragraphs(&clean::text(text))
}

/// The page of one month (or a part of it).
struct Page {
    month: (i32, u32),
    part: usize,
    day: Option<chrono::NaiveDate>,
    text: String,
    first: NaiveDateTime,
    last: NaiveDateTime,
}

/// Adds the pages of the chat `name`, whose id at the service is `id`.
pub fn pages(r: &mut Reader<'_>, service: Service, name: &str, id: &str, messages: &[Message]) {
    let mut page: Option<Page> = None;
    for message in messages {
        let month = (message.at.year(), message.at.month());
        let part = match &page {
            Some(p) if p.month == month && p.text.len() < CHAT_PAGE_BYTES => None,
            Some(p) if p.month == month => Some(p.part + 1),
            _ => Some(1),
        };
        if let Some(part) = part {
            if let Some(done) = page.take() {
                add(r, service, name, id, done);
            }
            page = Some(Page { month, part, day: None, text: String::new(), first: message.at, last: message.at });
        }
        let Some(p) = page.as_mut() else { continue };
        if p.day != Some(message.at.date()) {
            p.day = Some(message.at.date());
            if !p.text.is_empty() {
                p.text.push_str("\n\n");
            }
            p.text.push_str(&format!("## {}", message.at.date()));
        }
        p.last = message.at;
        let time = message.at.format("%H:%M");
        p.text.push_str("\n\n");
        if message.from.is_empty() {
            p.text.push_str(&format!("{time} {}", message.text));
        } else {
            p.text.push_str(&format!("**{}** {time}: {}", escape(&message.from), message.text));
        }
    }
    if let Some(done) = page {
        add(r, service, name, id, done);
    }
}

fn add(r: &mut Reader<'_>, service: Service, name: &str, id: &str, page: Page) {
    let (year, month) = page.month;
    let suffix = if page.part > 1 { format!(" ({})", page.part) } else { String::new() };
    let unix = |at: NaiveDateTime| {
        use chrono::TimeZone;
        chrono::Local.from_local_datetime(&at).earliest().and_then(|t| u64::try_from(t.timestamp()).ok())
    };
    r.note(NoteItem {
        service,
        source_id: format!("{id}/{year:04}-{month:02}/{}", page.part),
        notebook: notebook_name(name),
        title: format!("{} {year:04}-{month:02}{suffix}", clean::line(name, 200)),
        markdown: page.text,
        created: unix(page.first),
        modified: unix(page.last),
        exported: None,
            doubt: 0,
        tags: Vec::new(),
        pinned: false,
        front: Vec::new(),
        assets: Vec::new(),
    });
}
