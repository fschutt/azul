//! A message on its way back to a mail server: a line, a line feed, the message. A device writes a row of
//! them ([`frame`]), `azdrive deliver restore` reads them from its standard input.
//!
//! ```text
//! {"len":1234,"meta":{"v":1,"received":1765300000,"folder":"Inbox","keywords":["$seen"],"place":"Sent"}}\n<1234 bytes>
//! ```

use serde::{Deserialize, Serialize};

use crate::{error::DropError, plain::DropMeta};

/// The longest line in front of a message.
pub const MAX_LINE_BYTES: usize = 4096;

/// The line in front of a message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frame {
    pub len: u64,
    pub meta: DropMeta,
}

/// A message as one frame.
///
/// # Errors
///
/// [`DropError::BadPlain`] when the line cannot be written or is too long.
pub fn frame(meta: &DropMeta, message: &[u8]) -> Result<Vec<u8>, DropError> {
    let head = Frame {
        len: message.len() as u64,
        meta: meta.clone(),
    };
    let line = serde_json::to_string(&head).map_err(|_| DropError::BadPlain("line"))?;
    if line.len() > MAX_LINE_BYTES {
        return Err(DropError::BadPlain("line"));
    }
    let mut out = Vec::with_capacity(line.len() + 1 + message.len());
    out.extend_from_slice(line.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(message);
    Ok(out)
}
