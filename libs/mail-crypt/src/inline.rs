//! PGP inside a plain text ("inline"): encrypted blocks, cleartext signatures (RFC 9580, section 7),
//! keys, and the text around them.
//!
//! A text is cut into pieces and each piece says what it is. What stands outside a signature never
//! joins what stands inside it, and the text shown for a signed piece is exactly the text the signature
//! is checked over.

use crate::{
    armor::{self, Block, Kind},
    error::{cap, Error},
    limits::Limits,
    text::{is_blank, trim_end, Lines},
};

/// One piece of a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    /// Text that is neither signed nor encrypted.
    Text(Vec<u8>),
    /// An encrypted block (or a signed one that is not cleartext).
    Message(Block),
    /// A cleartext signature.
    Signed(ClearSigned),
    /// A public key.
    Key(Block),
    /// Something that begins as PGP and is not: the text of it as it stands, and why.
    Broken(Vec<u8>, Error),
}

/// A cleartext signature, read apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClearSigned {
    /// The signed text: lines joined by CR LF, without the blanks at their ends and without the last
    /// line end. The signature is made over these bytes, and these bytes are shown.
    pub text: Vec<u8>,
    /// The signature packets.
    pub signature: Vec<u8>,
}

const SIGNED: &[u8] = b"PGP SIGNED MESSAGE";

fn starts_signed(line: &[u8]) -> bool {
    armor::label_of(line, b"BEGIN ") == Some(SIGNED)
}

/// Whether the text has a line that begins a PGP block. Cheap: a mail without one is not read again.
#[must_use]
pub fn has_pgp(text: &[u8]) -> bool {
    Lines::new(text).any(|line| starts_signed(line.bytes) || armor::starts_block(line.bytes).is_some())
}

/// The cleartext signature that starts at the byte `start`, and where it ends.
///
/// # Errors
///
/// `Malformed` for a text that breaks the framework: a header other than `Hash`, a line that starts
/// with a dash and is not escaped, a character no text has (programs stop reading at different
/// places there), no signature after it. `TooLarge` above a cap.
fn signed_at(text: &[u8], start: usize, limits: &Limits) -> Result<(ClearSigned, usize), Error> {
    let mut lines = Lines::from(text, start);
    lines.next().filter(|line| starts_signed(line.bytes)).ok_or(Error::Malformed("cleartext"))?;
    let mut headers = 0usize;
    loop {
        let line = lines.next().ok_or(Error::Malformed("cleartext-header"))?;
        cap("armor-line", line.bytes.len(), limits.armor_line)?;
        if line.bytes.is_empty() {
            break;
        }
        headers += 1;
        cap("armor-headers", headers, limits.armor_headers)?;
        // Any other header would look like a part of the text and is not signed.
        let names = line.bytes.strip_prefix(b"Hash:").ok_or(Error::Malformed("cleartext-header"))?;
        if !names.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b',' | b'-')) {
            return Err(Error::Malformed("cleartext-header"));
        }
    }
    let mut signed = Vec::new();
    let mut first = true;
    loop {
        let line = lines.next().ok_or(Error::Malformed("cleartext-end"))?;
        if armor::starts_block(line.bytes) == Some(Kind::Signature) {
            let block = armor::block_at(text, line.range.start, limits)?;
            return Ok((ClearSigned { text: signed, signature: block.data }, block.range.end));
        }
        let content = match line.bytes.strip_prefix(b"- ") {
            Some(escaped) => escaped,
            None if line.bytes.starts_with(b"-") => return Err(Error::Malformed("cleartext-dash")),
            None => line.bytes,
        };
        let content = trim_end(content);
        if content.iter().any(|b| (*b < 0x20 && *b != b'\t') || *b == 0x7f) {
            return Err(Error::Malformed("cleartext-character"));
        }
        if !first {
            signed.extend_from_slice(b"\r\n");
        }
        first = false;
        signed.extend_from_slice(content);
    }
}

/// Cuts a text into its pieces. A text without PGP is one [`Piece::Text`]. A block that is broken is a
/// [`Piece::Broken`] with everything after it: what follows a broken block cannot be placed.
///
/// # Errors
///
/// `TooLarge` when the text itself is above its cap.
pub fn pieces(text: &[u8], limits: &Limits) -> Result<Vec<Piece>, Error> {
    cap("message", text.len(), limits.message)?;
    let mut out = Vec::new();
    let mut plain_from = 0usize;
    let mut found = 0usize;
    let mut lines = Lines::new(text);
    let keep_text = |out: &mut Vec<Piece>, to: usize, from: usize| {
        let part = text.get(from..to).unwrap_or_default();
        if !Lines::new(part).all(|line| is_blank(line.bytes)) {
            out.push(Piece::Text(part.to_vec()));
        }
    };
    while let Some(line) = lines.next() {
        let start = line.range.start;
        let read = if starts_signed(line.bytes) {
            signed_at(text, start, limits).map(|(signed, end)| (Piece::Signed(signed), end))
        } else if let Some(kind) = armor::starts_block(line.bytes) {
            armor::block_at(text, start, limits).map(|block| {
                let end = block.range.end;
                let piece = match kind {
                    Kind::Message => Piece::Message(block),
                    Kind::PublicKey => Piece::Key(block),
                    // A secret key or a lone signature in a text is shown as the text it is.
                    Kind::PrivateKey | Kind::Signature => Piece::Text(text.get(start..end).unwrap_or_default().to_vec()),
                };
                (piece, end)
            })
        } else {
            continue;
        };
        found += 1;
        // A digest of a list, or a file of many keys: what stands behind the last block that is looked at is text.
        if let Err(why) = cap("armor-blocks", found, limits.armor_blocks) {
            out.push(Piece::Broken(text.get(plain_from..).unwrap_or_default().to_vec(), why));
            return Ok(out);
        }
        keep_text(&mut out, start, plain_from);
        match read {
            Ok((piece, end)) => {
                out.push(piece);
                plain_from = end;
                lines = Lines::from(text, end);
            }
            Err(why) => {
                out.push(Piece::Broken(text.get(start..).unwrap_or_default().to_vec(), why));
                return Ok(out);
            }
        }
    }
    keep_text(&mut out, text.len(), plain_from);
    if out.is_empty() {
        out.push(Piece::Text(text.to_vec()));
    }
    Ok(out)
}

#[cfg(test)]
#[path = "inline_test.rs"]
mod inline_test;
