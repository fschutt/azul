//! What is inside a drop: one JSON line, a line feed, then the message exactly as it was received.
//!
//! ```text
//! {"v":1,"received":1765300000,"folder":"Inbox","keywords":["$seen"]}\n<the message bytes>
//! ```
//!
//! This is the plain text of the AZD1 drops of the Email Worker, with the keywords added: a device
//! files the message by `received` and its own hash, so the same message sealed twice lands on one
//! name.

use serde::{Deserialize, Serialize};

use crate::error::DropError;

/// The longest header line a drop is read with.
pub const MAX_META_LINE: usize = 1024;
/// How many keywords a drop carries (more are cut).
pub const MAX_KEYWORDS: usize = 32;
/// The longest keyword (a longer one is dropped).
pub const MAX_KEYWORD_CHARS: usize = 64;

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
        }
    }
}

/// The plain text of a drop: the line and the message.
///
/// # Errors
///
/// [`DropError::BadPlain`] if the line cannot be written.
pub fn encode(meta: &DropMeta, message: &[u8]) -> Result<Vec<u8>, DropError> {
    let line = serde_json::to_string(meta).map_err(|_| DropError::BadPlain("line"))?;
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
