//! ASCII armor (RFC 9580, section 6), read strictly and with caps, in front of the OpenPGP library:
//! the library gets binary data only.
//!
//! What is stricter than the RFC asks:
//!
//! - the header line stands at the start of a line and ends its line, as GnuPG wants it, so two
//!   programs never read two messages out of one text;
//! - the footer names the same kind as the header;
//! - the data lines hold base64 and nothing else. A line of another kind ends in an error.
//!
//! The CRC at the end is read over and not compared: RFC 9580 forbids to reject data for it, and the
//! integrity of a message comes from its signature or its encryption.

use core::ops::Range;

use base64::{engine::general_purpose::STANDARD, Engine as _};

use crate::{
    error::{cap, Error},
    limits::Limits,
    text::{is_blank, trim_end, Lines},
};

/// What an armor block holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Message,
    PublicKey,
    PrivateKey,
    Signature,
}

impl Kind {
    /// The words of the header line.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Kind::Message => "PGP MESSAGE",
            Kind::PublicKey => "PGP PUBLIC KEY BLOCK",
            Kind::PrivateKey => "PGP PRIVATE KEY BLOCK",
            Kind::Signature => "PGP SIGNATURE",
        }
    }

    fn of_label(label: &[u8]) -> Option<Kind> {
        [Kind::Message, Kind::PublicKey, Kind::PrivateKey, Kind::Signature].into_iter().find(|kind| kind.label().as_bytes() == label)
    }
}

/// A block that was read.
#[derive(Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    /// The binary data.
    pub data: Vec<u8>,
    /// The `Charset` header, when there is one (it says what the text inside a message is).
    pub charset: Option<String>,
    /// Where the block stands in the text, from its header line to the end of its footer line.
    pub range: Range<usize>,
}

impl core::fmt::Debug for Block {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Block").field("kind", &self.kind).field("len", &self.data.len()).field("range", &self.range).finish()
    }
}

/// The words between `-----BEGIN ` (or `-----END `) and the closing dashes of a line.
pub(crate) fn label_of<'a>(line: &'a [u8], start: &[u8]) -> Option<&'a [u8]> {
    trim_end(line).strip_prefix(b"-----")?.strip_prefix(start)?.strip_suffix(b"-----")
}

/// The kind of the block that starts with this line.
#[must_use]
pub fn starts_block(line: &[u8]) -> Option<Kind> {
    label_of(line, b"BEGIN ").and_then(Kind::of_label)
}

/// Whether the line is the CRC of the data: `=` and four base64 characters.
fn is_checksum(line: &[u8]) -> bool {
    line.len() == 5 && line.first() == Some(&b'=') && line.iter().skip(1).all(|b| is_base64(*b))
}

fn is_base64(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'+' || b == b'/'
}

/// Reads the block whose header line starts at the byte `start` of `text`.
///
/// # Errors
///
/// `TooLarge` above a cap, `Malformed` for anything that is not a complete block.
pub fn block_at(text: &[u8], start: usize, limits: &Limits) -> Result<Block, Error> {
    let mut lines = Lines::from(text, start);
    let first = lines.next().ok_or(Error::Malformed("armor-header"))?;
    let kind = starts_block(first.bytes).ok_or(Error::Malformed("armor-header"))?;
    let mut charset = None;
    let mut headers = 0usize;
    loop {
        let line = lines.next().ok_or(Error::Malformed("armor-header"))?;
        cap("armor-line", line.bytes.len(), limits.armor_line)?;
        if is_blank(line.bytes) {
            break;
        }
        headers += 1;
        cap("armor-headers", headers, limits.armor_headers)?;
        let colon = line.bytes.iter().position(|b| *b == b':').ok_or(Error::Malformed("armor-header"))?;
        let (name, value) = line.bytes.split_at(colon);
        if name.is_empty() || !name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-') {
            return Err(Error::Malformed("armor-header"));
        }
        if name.eq_ignore_ascii_case(b"charset") {
            let value = String::from_utf8_lossy(value.get(1..).unwrap_or_default());
            let value = value.trim();
            if value.len() <= 40 && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':')) {
                charset = Some(value.to_ascii_lowercase());
            }
        }
    }
    let mut base64 = Vec::new();
    let mut ended = false;
    loop {
        let line = lines.next().ok_or(Error::Malformed("armor-footer"))?;
        cap("armor-line", line.bytes.len(), limits.armor_line)?;
        let data = trim_end(line.bytes);
        if data.starts_with(b"-") {
            if label_of(data, b"END ").and_then(Kind::of_label) != Some(kind) {
                return Err(Error::Malformed("armor-footer"));
            }
            let data = STANDARD.decode(&base64).map_err(|_| Error::Malformed("armor-base64"))?;
            if data.is_empty() {
                return Err(Error::Malformed("armor-empty"));
            }
            return Ok(Block { kind, data, charset, range: start..line.range.end });
        }
        if data.is_empty() {
            continue;
        }
        if ended {
            return Err(Error::Malformed("armor-base64"));
        }
        if is_checksum(data) {
            ended = true;
            continue;
        }
        if !data.iter().all(|b| is_base64(*b) || *b == b'=') {
            return Err(Error::Malformed("armor-base64"));
        }
        cap("armor", base64.len() + data.len(), limits.message)?;
        base64.extend_from_slice(data);
    }
}

/// Every block of a text, in its order; text around them is skipped.
///
/// # Errors
///
/// `TooLarge` above a cap, `Malformed` when a block is started and not complete.
pub fn blocks(text: &[u8], limits: &Limits) -> Result<Vec<Block>, Error> {
    cap("armor", text.len(), limits.message)?;
    let mut out = Vec::new();
    let mut lines = Lines::new(text);
    while let Some(line) = lines.next() {
        if starts_block(line.bytes).is_none() {
            continue;
        }
        cap("armor-blocks", out.len() + 1, limits.armor_blocks)?;
        let block = block_at(text, line.range.start, limits)?;
        lines = Lines::from(text, block.range.end);
        out.push(block);
    }
    Ok(out)
}

/// The data of `input`: the one block of `kind` in it, or `input` itself when it is binary OpenPGP
/// data (its first byte has the highest bit set, which no text has).
///
/// # Errors
///
/// `Malformed` when there is no block of the kind or more than one, and the errors of [`blocks`].
pub fn data_of(input: &[u8], kind: Kind, limits: &Limits) -> Result<Vec<u8>, Error> {
    if input.first().is_some_and(|b| b & 0x80 != 0) {
        cap("armor", input.len(), limits.message)?;
        return Ok(input.to_vec());
    }
    let mut found = blocks(input, limits)?;
    found.retain(|block| block.kind == kind);
    match (found.pop(), found.is_empty()) {
        (Some(block), true) => Ok(block.data),
        _ => Err(Error::Malformed("armor-kind")),
    }
}

/// The checksum of an armor block, 24 bits (RFC 9580, section 6.1). It protects nothing and no reader has to look at it.
/// It is written because the GnuPG of Ubuntu's security update 2.4.4-2ubuntu17.6 (and others with the same patch)
/// refuses a block that has neither this line nor padding at its end (Launchpad 2173093): one in three.
fn checksum(data: &[u8]) -> u32 {
    let mut sum = 0x00b7_04ce_u32;
    for byte in data {
        sum ^= u32::from(*byte) << 16;
        for _ in 0..8 {
            let high = sum & 0x0080_0000 != 0;
            sum = (sum << 1) & 0x00ff_ffff;
            if high {
                sum ^= 0x0086_4cfb;
            }
        }
    }
    sum
}

/// `data` as an armor block with CR LF line ends, without a `Version` header (it would tell which
/// program and version wrote the mail) and with the [`checksum`].
#[must_use]
pub fn write(kind: Kind, data: &[u8]) -> String {
    let encoded = STANDARD.encode(data);
    let mut out = String::with_capacity(encoded.len() + encoded.len() / 32 + 96);
    out.push_str("-----BEGIN ");
    out.push_str(kind.label());
    out.push_str("-----\r\n\r\n");
    for (at, c) in encoded.char_indices() {
        if at > 0 && at % 64 == 0 {
            out.push_str("\r\n");
        }
        out.push(c);
    }
    out.push_str("\r\n=");
    out.push_str(&STANDARD.encode(checksum(data).to_be_bytes().get(1..).unwrap_or_default()));
    out.push_str("\r\n-----END ");
    out.push_str(kind.label());
    out.push_str("-----\r\n");
    out
}

#[cfg(test)]
#[path = "armor_test.rs"]
mod armor_test;
