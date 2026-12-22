//! What is inside a drop: one JSON line, a line feed, then the message exactly as it was received.
//!
//! ```text
//! {"v":1,"received":1765300000,"folder":"Inbox","keywords":["$seen"]}\n<the message bytes>
//! ```
//!
//! This is the plain text of the AZD1 drops of the Email Worker, with the keywords added: a device
//! files the message by `received` and its own hash, so the same message sealed twice lands on one
//! name.
//!
//! Two more fields are there when the mail server's own copy sealed the message: `mailbox`, the address
//! whose mailbox held it (a drive takes the mail of many), and `place`, the folder when it is neither the
//! Inbox nor the Junk folder (`Sent`, `Projects/2026`). Both are inside the seal. A reader that does not
//! know them files the message by `folder`.

use serde::{Deserialize, Serialize};

use crate::error::DropError;

/// The longest header line a drop is read with.
pub const MAX_META_LINE: usize = 1024;
/// How many keywords a drop carries (more are cut).
pub const MAX_KEYWORDS: usize = 32;
/// The longest keyword (a longer one is dropped).
pub const MAX_KEYWORD_CHARS: usize = 64;
/// The longest mailbox address that is written.
pub const MAX_MAILBOX_BYTES: usize = 254;
/// The longest folder path that is written.
pub const MAX_PLACE_BYTES: usize = 400;

/// The folder a message was in when it was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Folder {
    Inbox,
    Spam,
}

/// The JSON line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropMeta {
    /// The layout of this line: 1.
    pub v: u8,
    /// When the server received the message, seconds since 1970.
    pub received: u64,
    pub folder: Folder,
    /// The flags at that moment (`$seen`, `$flagged`, ...).
    #[serde(default)]
    pub keywords: Vec<String>,
    /// The address of the mailbox the message was in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mailbox: Option<String>,
    /// The folder it was in, when that is neither of the two of `folder`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
}

fn capped(text: &str, max: usize) -> Option<String> {
    (!text.is_empty() && text.len() <= max && !text.chars().any(char::is_control))
        .then(|| text.to_string())
}

impl DropMeta {
    /// A line for a message of `folder` received at `received`, with the keywords capped.
    #[must_use]
    pub fn new(received: u64, folder: Folder, keywords: &[String]) -> DropMeta {
        let keywords = keywords
            .iter()
            .filter(|k| {
                !k.is_empty() && k.chars().count() <= MAX_KEYWORD_CHARS && !k.contains(['\n', '\r'])
            })
            .take(MAX_KEYWORDS)
            .cloned()
            .collect();
        DropMeta {
            v: 1,
            received,
            folder,
            keywords,
            mailbox: None,
            place: None,
        }
    }

    /// The same line with the mailbox the message was in and, for a folder other than the two, the
    /// folder's path. A text that is empty, too long or has a control character is left out.
    #[must_use]
    pub fn of(mut self, mailbox: &str, place: Option<&str>) -> DropMeta {
        self.mailbox = capped(mailbox, MAX_MAILBOX_BYTES);
        self.place = place.and_then(|p| capped(p, MAX_PLACE_BYTES));
        self
    }
}

/// The plain text of a drop: the line and the message. The line is never longer than a reader takes
/// ([`MAX_META_LINE`]): the last keywords are left out until it fits, then the folder's path.
///
/// # Errors
///
/// [`DropError::BadPlain`] if the line cannot be written.
pub fn encode(meta: &DropMeta, message: &[u8]) -> Result<Vec<u8>, DropError> {
    let text = |meta: &DropMeta| serde_json::to_string(meta).map_err(|_| DropError::BadPlain("line"));
    let mut line = text(meta)?;
    if line.len() > MAX_META_LINE {
        let mut less = meta.clone();
        while line.len() > MAX_META_LINE && less.keywords.pop().is_some() {
            line = text(&less)?;
        }
        if line.len() > MAX_META_LINE {
            less.place = None;
            line = text(&less)?;
        }
        if line.len() > MAX_META_LINE {
            return Err(DropError::BadPlain("line"));
        }
    }
    let mut out = Vec::with_capacity(line.len() + 1 + message.len());
    out.extend_from_slice(line.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(message);
    Ok(out)
}

/// The line and the message of a plain text.
///
/// # Errors
///
/// [`DropError::BadPlain`] with the reason: no line feed in the first [`MAX_META_LINE`] bytes, not
/// JSON, a layout other than 1, or a folder that is none of the two.
pub fn decode(plain: &[u8]) -> Result<(DropMeta, &[u8]), DropError> {
    let window = plain
        .get(..plain.len().min(MAX_META_LINE + 1))
        .unwrap_or(plain);
    let Some(end) = window.iter().position(|b| *b == b'\n') else {
        return Err(DropError::BadPlain("no-line"));
    };
    let line = plain.get(..end).ok_or(DropError::BadPlain("no-line"))?;
    let meta: DropMeta = serde_json::from_slice(line).map_err(|_| DropError::BadPlain("json"))?;
    if meta.v != 1 {
        return Err(DropError::BadPlain("layout"));
    }
    let message = plain.get(end + 1..).ok_or(DropError::BadPlain("no-line"))?;
    Ok((meta, message))
}
