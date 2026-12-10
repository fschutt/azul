//! What one sealed record of a room carries. AzMeet writes the plain kind (a text); AzChat also writes edits, deletes,
//! reactions and call links. The JSON is a superset of [`crate::crypto::Plain`]: the three fields every reader knows
//! (`text`, `name`, `ts`) are always there, the others are left out when empty. So a device that knows only the plain
//! kind still opens every record, and a kind added later is read as [`Kind::Other`] and ignored. Pure: no azul types.

use serde::{Deserialize, Serialize};

/// The longest text of a record of AzChat, in bytes (AzMeet's in-call chat keeps `chat::MAX_CHAT_BYTES`).
pub const MAX_ENTRY_BYTES: usize = 4000;
/// How many people one message can mention.
pub const MAX_MENTIONS: usize = 20;
/// How many files one message can carry.
pub const MAX_FILES: usize = 4;
/// The longest file name, in bytes.
pub const MAX_FILE_NAME_BYTES: usize = 128;
/// The longest link of a file or a call, in bytes.
pub const MAX_LINK_BYTES: usize = 1024;
/// The most a file may carry inline, in bytes (bigger files are shared as a link into the drive).
pub const MAX_INLINE_BYTES: usize = 256 * 1024;
/// The longest reaction name, in bytes.
pub const MAX_REACTION_BYTES: usize = 24;

/// What a record is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A message (and the only kind AzMeet lists).
    #[default]
    Msg,
    /// A new text for an earlier message of the same writer (`to`).
    Edit,
    /// The writer's earlier message `to` is gone.
    Del,
    /// A reaction `r` to the message `to`, put on or taken back (`on`).
    React,
    /// A meeting the writer started: `link` opens it.
    Call,
    /// A kind a later version adds: read, kept, not shown.
    #[serde(other)]
    Other,
}

impl Kind {
    fn is_msg(&self) -> bool {
        *self == Kind::Msg
    }
}

/// A file a message carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub name: String,
    pub size: u64,
    /// A path in the team drive or a link, empty for a file that travels inline.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub link: String,
    /// The file itself in base64, when it is small enough to travel with the message.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub data: String,
}

/// One record, opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub text: String,
    /// The writer's name when it wrote.
    pub name: String,
    /// When it wrote, milliseconds since 1970 (the writer's clock).
    pub ts: u64,
    #[serde(rename = "k", default, skip_serializing_if = "Kind::is_msg")]
    pub kind: Kind,
    /// The message this edits, deletes or reacts to; for a message, the one it answers (its thread).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// The reaction, from a fixed set the app draws.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r: Option<String>,
    /// A reaction put on (the default) or taken back.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub on: bool,
    /// The devices of the people a message mentions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<Attachment>,
    /// The meeting of a call record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

fn yes() -> bool {
    true
}

fn is_yes(on: &bool) -> bool {
    *on
}

/// `text` cut to at most `max` bytes at a character boundary.
fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

impl Entry {
    fn base(kind: Kind, text: String, ts: u64) -> Entry {
        Entry {
            text,
            name: String::new(),
            ts,
            kind,
            to: None,
            r: None,
            on: true,
            mentions: Vec::new(),
            files: Vec::new(),
            link: None,
        }
    }

    /// A message; `reply_to` is the message it answers (the thread it belongs to).
    pub fn message(text: &str, reply_to: Option<&str>, ts: u64) -> Entry {
        let mut e = Entry::base(Kind::Msg, text.to_string(), ts);
        e.to = reply_to.map(str::to_string);
        e
    }

    pub fn edit(to: &str, text: &str, ts: u64) -> Entry {
        let mut e = Entry::base(Kind::Edit, text.to_string(), ts);
        e.to = Some(to.to_string());
        e
    }

    pub fn delete(to: &str, ts: u64) -> Entry {
        let mut e = Entry::base(Kind::Del, String::new(), ts);
        e.to = Some(to.to_string());
        e
    }

    pub fn react(to: &str, reaction: &str, on: bool, ts: u64) -> Entry {
        let mut e = Entry::base(Kind::React, String::new(), ts);
        e.to = Some(to.to_string());
        e.r = Some(reaction.to_string());
        e.on = on;
        e
    }

    pub fn call(link: &str, ts: u64) -> Entry {
        let mut e = Entry::base(Kind::Call, String::new(), ts);
        e.link = Some(link.to_string());
        e
    }

    /// This record within the limits every reader holds it to: the text trimmed and cut, the lists and the names cut, a
    /// file bigger than [`MAX_INLINE_BYTES`] inline turned into a name only. `None` when nothing of the record is left
    /// (an empty message without files, an edit or a reaction without its target, a call without a link, a kind this
    /// version does not know).
    pub fn limited(mut self) -> Option<Entry> {
        self.text = cut(self.text.trim(), MAX_ENTRY_BYTES).trim_end().to_string();
        self.mentions.truncate(MAX_MENTIONS);
        self.files.truncate(MAX_FILES);
        for f in &mut self.files {
            f.name = cut(&f.name, MAX_FILE_NAME_BYTES).to_string();
            f.link = cut(&f.link, MAX_LINK_BYTES).to_string();
            // The base64 of a file is about four thirds of it.
            if f.data.len() > MAX_INLINE_BYTES / 3 * 4 {
                f.data.clear();
            }
        }
        if let Some(r) = &mut self.r {
            *r = cut(r, MAX_REACTION_BYTES).to_string();
        }
        if let Some(l) = &mut self.link {
            *l = cut(l, MAX_LINK_BYTES).to_string();
        }
        let has_target = self.to.as_ref().is_some_and(|t| !t.is_empty());
        let keep = match self.kind {
            Kind::Msg => !self.text.is_empty() || !self.files.is_empty(),
            Kind::Edit => has_target && !self.text.is_empty(),
            Kind::Del => has_target,
            Kind::React => has_target && self.r.as_ref().is_some_and(|r| !r.is_empty()),
            Kind::Call => self.link.as_ref().is_some_and(|l| !l.is_empty()),
            Kind::Other => false,
        };
        keep.then_some(self)
    }
}

#[cfg(test)]
#[path = "entry_test.rs"]
mod entry_test;
